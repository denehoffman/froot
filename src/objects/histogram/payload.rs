//! Checked ROOT histogram frames and native TArray payloads.
use super::layouts::{self, Layouts, Specification, Storage};
use super::{
    Axis, Dimension, EmptyList, Header, Histogram, Name, Style, Values, fill_uniform, valid_bounds,
    valid_edges,
};
use crate::PrimitiveSlice;
use crate::io::ByteSource;
use crate::objects::declaration::Class;
use crate::objects::{BoundObject, NamedObject, UserInfoProperties, binding, codec};
use crate::resources::BudgetArray;
use crate::wire::{Encoder, Wire};
use crate::{Directory, EncoderRegistry, Error, ErrorKind, KeyDescriptor, MemoryBudget};
use std::io::{self, Seek, Write};

impl<T, const D: usize> Histogram<T, D> {
    fn parse(wire: &mut Wire<'_>, budget: &MemoryBudget, layouts: &Layouts) -> Result<Self, Error>
    where
        T: Storage,
    {
        let (version, mut object) = wire.frame_any()?;
        let layout = layouts
            .base(version)
            .ok_or_else(|| object.unsupported("unqualified histogram frame version"))?;
        // The outer class stores one histogram base followed by its TArray.
        // TH2 and TH3 each wrap a TH1 and have distinct statistics suffixes.
        let mut wrapper = match D {
            1 => None,
            2 => Some(object.frame(5)?),
            3 => Some(object.frame(6)?),
            _ => unreachable!("qualified dimension"),
        };
        let mut base = wrapper
            .as_mut()
            .unwrap_or(&mut object)
            .frame(layout.version)?;
        let named = Name::read(&mut base, budget)?;
        let line = read_frame(&mut base, 2)?;
        let fill = read_frame(&mut base, 2)?;
        let (marker_version, mut marker_frame) = base.frame_any()?;
        if !matches!(marker_version, 2 | 3) {
            return Err(marker_frame.unsupported("TAttMarker version in histogram"));
        }
        let marker = marker_frame.take(8)?.try_into().unwrap();
        marker_frame.finish()?;
        let cells = base.count()?;
        if cells == 0
            || cells
                .checked_mul(size_of::<T>())
                .and_then(|bytes| bytes.checked_add(4))
                != Some(object.remaining())
        {
            return Err(object.bad("histogram cell count differs from its bin array extent"));
        }
        let mut remaining = cells;
        let mut axis = |i| {
            Axis::read(
                &mut base,
                budget,
                (i < D).then_some(&mut remaining),
                layouts,
            )
        };
        let axes = [axis(0)?, axis(1)?, axis(2)?];
        if remaining != 1 {
            return Err(base.bad("histogram cell count differs from its axis product"));
        }
        let bars = base.take(4)?.try_into().unwrap();
        let statistics = doubles(&mut base)?;
        let contour = read_array(&mut base, budget)?;
        let sumw2 = read_array(&mut base, budget)?;
        if !sumw2.as_slice().is_empty() && sumw2.as_slice().len() != cells {
            return Err(base.bad("histogram squared-error array differs from its cell count"));
        }
        let options = Values::copy_from(base.string()?, budget)?;
        let functions = EmptyList::read(&mut base, budget)?;
        if base.count()? != 0 || base.u8()? != 0 {
            return Err(base.unsupported("histogram fill buffer"));
        }
        let error_option = base.u32()?;
        // TH1 v7 uses the global policy. kNeutral preserves that behavior in v8.
        let stat_overflows = if layout.stat_overflows {
            base.u32()?
        } else {
            2
        };
        if error_option > 2 || stat_overflows > 2 {
            return Err(base.unsupported("histogram error or overflow statistics mode"));
        }
        base.finish()?;
        let dimension = match wrapper {
            None => Dimension::One,
            Some(mut frame) => {
                let extra = if D == 2 {
                    Dimension::Two(doubles(&mut frame)?)
                } else {
                    frame.frame(1)?.finish()?; // TAtt3D
                    Dimension::Three(doubles(&mut frame)?)
                };
                frame.finish()?;
                extra
            }
        };
        let bins = read_array(&mut object, budget)?;
        if bins.as_slice().len() != cells {
            return Err(object.bad("histogram bin array differs from its cell count"));
        }
        object.finish()?;
        Ok(Self {
            bins,
            header: Header {
                named,
                axes,
                dimension,
                sumw2,
                contour,
                style: Style {
                    line,
                    fill,
                    marker,
                    bars,
                },
                statistics,
                options,
                functions,
                error_option,
                stat_overflows,
            },
        })
    }
}

impl Header {
    fn write<W: Write + Seek>(&self, cells: usize, encoder: &mut Encoder<'_, W>) -> io::Result<()> {
        let (version, moments): (u16, &[f64]) = match &self.dimension {
            Dimension::One => return self.write_th1(cells, encoder),
            Dimension::Two(values) => (5, values),
            Dimension::Three(values) => (6, values),
        };
        let frame = encoder.begin_frame(version)?;
        self.write_th1(cells, encoder)?;
        if matches!(self.dimension, Dimension::Three(_)) {
            write_frame(encoder, 1, &[])?; // TAtt3D
        }
        for value in moments {
            encoder.u64(value.to_bits())?;
        }
        encoder.end_frame(frame)
    }

    fn write_th1<W: Write + Seek>(
        &self,
        cells: usize,
        encoder: &mut Encoder<'_, W>,
    ) -> io::Result<()> {
        let base = encoder.begin_frame(8)?;
        self.named.write(encoder)?;
        write_frame(encoder, 2, &self.style.line)?;
        write_frame(encoder, 2, &self.style.fill)?;
        write_frame(encoder, 3, &self.style.marker)?;
        encoder.u32(cells as u32)?;
        for axis in &self.axes {
            axis.write(encoder)?;
        }
        encoder.bytes(&self.style.bars)?;
        for statistic in self.statistics {
            encoder.u64(statistic.to_bits())?;
        }
        write_array(encoder, self.contour.as_slice())?;
        write_array(encoder, self.sumw2.as_slice())?;
        encoder.string(self.options.as_slice())?;
        self.functions.write(encoder)?;
        encoder.u32(0)?;
        encoder.u8(0)?;
        encoder.u32(self.error_option)?;
        encoder.u32(self.stat_overflows)?;
        encoder.end_frame(base)
    }
}

fn properties(wire: &mut Wire<'_>) -> Result<UserInfoProperties, Error> {
    let (unique_id, bits) = wire.tobject_status()?;
    Ok(UserInfoProperties {
        unique_id,
        status_bits: bits & !binding::LIFETIME_BITS,
    })
}

impl Name {
    fn read(wire: &mut Wire<'_>, budget: &MemoryBudget) -> Result<Self, Error> {
        let mut wire = wire.frame(1)?;
        let properties = properties(&mut wire)?;
        let name = Values::copy_from(wire.string()?, budget)?;
        let title = Values::copy_from(wire.string()?, budget)?;
        wire.finish()?;
        Ok(Self {
            properties,
            name,
            title,
        })
    }

    fn write<W: Write + Seek>(&self, encoder: &mut Encoder<'_, W>) -> io::Result<()> {
        let start = encoder.begin_frame(1)?;
        binding::tobject(encoder, self.properties)?;
        encoder.string(self.name.as_slice())?;
        encoder.string(self.title.as_slice())?;
        encoder.end_frame(start)
    }
}

impl Axis {
    fn read(
        wire: &mut Wire<'_>,
        budget: &MemoryBudget,
        remaining_cells: Option<&mut usize>,
        layouts: &Layouts,
    ) -> Result<Self, Error> {
        let (version, mut wire) = wire.frame_any()?;
        let layout = layouts
            .axis(version)
            .ok_or_else(|| wire.unsupported("unqualified TAxis frame version"))?;
        let named = Name::read(&mut wire, budget)?;
        let appearance = read_frame(&mut wire, 4)?;
        let bins = wire.count()?;
        let min = f64::from_bits(wire.u64()?);
        let max = f64::from_bits(wire.u64()?);
        let mut edges = read_array(&mut wire, budget)?;
        let uniform = edges.as_slice().is_empty();
        if !valid_bounds(bins, min, max) {
            return Err(wire.bad("invalid histogram axis range or bin count"));
        }
        // Bound each active axis by the validated payload before expanding it.
        let active = remaining_cells.is_some();
        if let Some(cells) = remaining_cells {
            if !(*cells).is_multiple_of(bins + 2) {
                return Err(wire.bad("histogram axis disagrees with cell count"));
            }
            *cells /= bins + 2;
        }
        if uniform {
            if !(max - min).is_finite() {
                return Err(wire.bad("unresolvable histogram bin width"));
            }
            // Inactive display axes need only their ordered endpoints.
            if active {
                let mut values = BudgetArray::filled(budget, bins + 1, 0., 0)?;
                fill_uniform(values.as_mut_slice(), min, max);
                edges = Values::Loaded(values);
            } else {
                edges = Values::copy_from(&[min, max], budget)?;
            }
        }
        let data = edges.as_slice();
        if ((!uniform || active) && data.len() != bins + 1)
            || data.first() != Some(&min)
            || data.last() != Some(&max)
            || !valid_edges(data)
        {
            return Err(wire.bad("invalid histogram axis edges"));
        }
        let display: [u8; 11] = wire.take(11)?.try_into().unwrap();
        if display[10] > 1 {
            return Err(wire.bad("invalid histogram axis time-display flag"));
        }
        let time_format = Values::copy_from(wire.string()?, budget)?;
        if wire.u32()? != 0 || (layout.modified_labels && wire.u32()? != 0) {
            return Err(wire.unsupported("histogram axis labels or label overrides"));
        }
        wire.finish()?;
        Ok(Self {
            named,
            bins,
            bounds: [min, max],
            edges,
            uniform,
            appearance,
            display,
            time_format,
        })
    }

    fn write<W: Write + Seek>(&self, encoder: &mut Encoder<'_, W>) -> io::Result<()> {
        let frame = encoder.begin_frame(10)?;
        self.named.write(encoder)?;
        write_frame(encoder, 4, &self.appearance)?;
        let edges = self.edges.as_slice();
        encoder.u32(self.bins as u32)?;
        encoder.u64(self.bounds[0].to_bits())?;
        encoder.u64(self.bounds[1].to_bits())?;
        write_array(encoder, if self.uniform { &[] } else { edges })?;
        encoder.bytes(&self.display)?;
        encoder.string(self.time_format.as_slice())?;
        encoder.u32(0)?;
        encoder.u32(0)?;
        encoder.end_frame(frame)
    }
}

impl EmptyList {
    fn read(wire: &mut Wire<'_>, budget: &MemoryBudget) -> Result<Self, Error> {
        let mut wire = wire.frame(5)?;
        let properties = properties(&mut wire)?;
        let name = Values::copy_from(wire.string()?, budget)?;
        if wire.count()? != 0 {
            return Err(wire.unsupported("histogram functions or attachments"));
        }
        wire.finish()?;
        Ok(Self { properties, name })
    }

    fn write<W: Write + Seek>(&self, encoder: &mut Encoder<'_, W>) -> io::Result<()> {
        let frame = encoder.begin_frame(5)?;
        binding::tobject(encoder, self.properties)?;
        encoder.string(self.name.as_slice())?;
        encoder.u32(0)?;
        encoder.end_frame(frame)
    }
}

fn doubles<const N: usize>(wire: &mut Wire<'_>) -> Result<[f64; N], Error> {
    let mut values = [0.; N];
    for value in &mut values {
        *value = f64::from_bits(wire.u64()?);
    }
    Ok(values)
}

fn read_array<T: Storage>(wire: &mut Wire<'_>, budget: &MemoryBudget) -> Result<Values<T>, Error> {
    let len = wire.count()?;
    let extent = len
        .checked_mul(size_of::<T>())
        .ok_or_else(|| wire.bad("invalid histogram array extent"))?;
    let bytes = wire.take(extent)?;
    let mut values = BudgetArray::filled(budget, len, T::default(), 0)?;
    let words = bytes.chunks_exact(size_of::<T>());
    for (slot, word) in values.as_mut_slice().iter_mut().zip(words) {
        *slot = T::from_bytes(word);
    }
    Ok(Values::Loaded(values))
}

fn write_array<W: Write + Seek>(encoder: &mut Encoder<'_, W>, values: &[f64]) -> io::Result<()> {
    encoder.u32(values.len() as u32)?;
    for &value in values {
        encoder.u64(value.to_bits())?;
    }
    Ok(())
}

fn read_frame<const N: usize>(wire: &mut Wire<'_>, version: u16) -> Result<[u8; N], Error> {
    let mut frame = wire.frame(version)?;
    let data = frame.take(N)?.try_into().unwrap();
    frame.finish()?;
    Ok(data)
}

fn write_frame<W: Write + Seek>(
    encoder: &mut Encoder<'_, W>,
    version: u16,
    body: &[u8],
) -> io::Result<()> {
    let frame = encoder.begin_frame(version)?;
    encoder.bytes(body)?;
    encoder.end_frame(frame)
}

// Borrow the complete histogram for both measurement and emission. No
// conversion or second copy of the bin array is needed at the writer boundary.
pub(in crate::objects) struct View<'a> {
    pub(in crate::objects) class: &'static Class,
    array: &'static Class,
    header: &'a Header,
    bins: PrimitiveSlice<'a>,
}

impl View<'_> {
    pub(in crate::objects) fn visit_declarations(
        &self,
        visit: &mut dyn FnMut(&'static Class) -> Result<(), Error>,
    ) -> Result<(), Error> {
        layouts::declarations(self.class, self.array, &self.header.dimension, visit)
    }

    pub(in crate::objects) fn emit<W: Write + Seek>(
        &self,
        encoder: &mut Encoder<'_, W>,
    ) -> io::Result<()> {
        let frame = encoder.begin_frame(self.class.version as u16)?;
        self.header.write(self.bins.len(), encoder)?;
        encoder.u32(self.bins.len() as u32)?;
        macro_rules! write_bins {
            ($values:expr) => {
                for value in $values {
                    encoder.bytes(&value.to_be_bytes())?;
                }
            };
        }
        match self.bins {
            PrimitiveSlice::I8(values) => write_bins!(values),
            PrimitiveSlice::I16(values) => write_bins!(values),
            PrimitiveSlice::I32(values) => write_bins!(values),
            PrimitiveSlice::I64(values) => write_bins!(values),
            PrimitiveSlice::F32(values) => write_bins!(values),
            PrimitiveSlice::F64(values) => write_bins!(values),
            _ => unreachable!("qualified bin type"),
        }
        encoder.end_frame(frame)
    }
}

impl<T: Storage, const D: usize> NamedObject for Histogram<T, D> where Self: Specification {}

impl<T: Storage, const D: usize> codec::Codec for Histogram<T, D>
where
    Self: Specification,
{
    const CLASS: &'static [u8] = Self::DECLARATION.name;

    fn read<S: ByteSource>(
        directory: &Directory<'_, S>,
        key: &KeyDescriptor<'_>,
    ) -> Result<Self, Error> {
        let (catalog, budget) = directory.named_object_context()?;
        let dictionary_error = || {
            Error::new(
                ErrorKind::Unsupported,
                "unqualified histogram class dictionary",
                key.offset(),
                0,
            )
        };
        let layouts =
            Layouts::qualify(&catalog, Self::DECLARATION, D).ok_or_else(dictionary_error)?;
        drop(catalog);
        let payload = directory.named_object_payload(key, Self::CLASS)?;
        let mut wire = Wire::new(
            payload.as_slice(),
            key.offset() + u64::from(key.key_bytes()),
        )
        .in_compressed_unit(key.compressed_extent());
        let histogram = Self::parse(&mut wire, &budget, &layouts)?;
        wire.finish()?;
        Ok(histogram)
    }

    fn bind<'a>(
        &'a self,
        _budget: &MemoryBudget,
        _registry: &EncoderRegistry,
    ) -> Result<BoundObject<'a>, Error> {
        Ok(BoundObject::bind_histogram(View {
            class: Self::DECLARATION,
            array: T::ARRAY,
            header: &self.header,
            bins: T::slice(self.bins.as_slice()),
        }))
    }
}
