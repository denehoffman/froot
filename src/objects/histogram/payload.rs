//! Checked ROOT histogram frames and native TArray payloads.
use super::layouts::{self, Layouts, Specification, Storage};
use super::{
    Axis, Dimension, Header, Histogram, Name, Style, TList, Values, fill_uniform, valid_bounds,
    valid_edges,
};
use crate::PrimitiveSlice;
use crate::io::ByteSource;
use crate::objects::declaration::Class;
use crate::objects::native::Model;
use crate::objects::{
    BoundObject, NamedObject, codec,
    plots::{self, Pointers, doubles, read_frame, write_frame},
};
use crate::resources::BudgetArray;
use crate::wire::{Encoder, Wire};
use crate::{Directory, EncoderRegistry, Error, KeyDescriptor, MemoryBudget};
use std::io::{self, Seek, Write};

impl<T, const D: usize> Histogram<T, D> {
    pub(in crate::objects) fn embedded(
        wire: &mut Wire<'_>,
        budget: &MemoryBudget,
        pointers: &mut Pointers,
    ) -> Result<Self, Error>
    where
        T: Storage,
        Self: Specification,
    {
        let layouts = pointers
            .catalog
            .as_ref()
            .and_then(Layouts::qualify::<T, D>)
            .ok_or_else(|| wire.unsupported("unqualified histogram dictionary"))?;
        Self::parse(wire, budget, &layouts, pointers)
    }
    pub(in crate::objects) fn parse(
        wire: &mut Wire<'_>,
        budget: &MemoryBudget,
        layouts: &Layouts,
        pointers: &mut Pointers,
    ) -> Result<Self, Error>
    where
        T: Storage,
    {
        if let Some((version, layout)) = layouts.bare {
            if wire.u16()? != version
                || (layout.wrapper.is_some() && Some(wire.u16()?) != layout.wrapper)
                || wire.u16()? != layout.th1
            {
                return Err(wire.unsupported("legacy histogram version"));
            }
            let (mut header, cells) = Self::read_header(
                wire,
                budget,
                layouts,
                pointers,
                layout,
                Some(wire.remaining()),
            )?;
            header.dimension = Self::dimension(wire, layout.wrapper)?;
            return Self::read_bins(wire, budget, header, cells);
        }
        let (version, mut object) = wire.frame_any()?;
        let layout = layouts
            .base(version)
            .ok_or_else(|| object.unsupported("unqualified histogram frame version"))?;
        // The outer class stores one histogram base followed by its TArray.
        // TH2 and TH3 each wrap a TH1 and have distinct statistics suffixes.
        let mut wrapper = layout
            .wrapper
            .map(|version| object.frame(version))
            .transpose()?;
        let mut base = wrapper.as_mut().unwrap_or(&mut object).frame(layout.th1)?;
        let (mut header, cells) = Self::read_header(
            &mut base,
            budget,
            layouts,
            pointers,
            layout,
            Some(object.remaining()),
        )?;
        base.finish()?;
        if let Some(mut frame) = wrapper {
            header.dimension = Self::dimension(&mut frame, layout.wrapper)?;
            frame.finish()?;
        }
        let result = Self::read_bins(&mut object, budget, header, cells)?;
        object.finish()?;
        Ok(result)
    }

    fn dimension(frame: &mut Wire<'_>, wrapper: Option<u16>) -> Result<Dimension, Error> {
        Ok(match D {
            1 => Dimension::One,
            2 => Dimension::Two(doubles(frame)?),
            _ => {
                frame.frame(1)?.finish()?;
                // TH3 v3 predates the seven Y and Z accumulators. ROOT
                // initializes those missing members to zero on evolution.
                Dimension::Three(if wrapper == Some(3) {
                    [0.; 7]
                } else {
                    doubles(frame)?
                })
            }
        })
    }

    fn read_header(
        base: &mut Wire<'_>,
        budget: &MemoryBudget,
        layouts: &Layouts,
        pointers: &mut Pointers,
        layout: layouts::Base,
        available: Option<usize>,
    ) -> Result<(Header, usize), Error>
    where
        T: Storage,
    {
        let named = Name::read(base, budget)?;
        let style = Style::read(base, layout.style, layout.marker)?;
        let cells = base.count()?;
        if cells == 0
            || available.is_some_and(|available| {
                cells
                    .checked_mul(size_of::<T>())
                    .and_then(|bytes| bytes.checked_add(4))
                    .is_none_or(|bytes| {
                        if layout.th1 == 3 {
                            bytes > available
                        } else {
                            bytes != available
                        }
                    })
            })
        {
            return Err(base.bad("histogram cell count differs from its bin array extent"));
        }
        // A polygon histogram has a list of irregular bins. Its display
        // axes do not determine the length of a dense array.
        let mut remaining = if available.is_some() { cells } else { 1 };
        let mut axis = |i| {
            Axis::read(
                base,
                budget,
                (available.is_some() && i < D).then_some(&mut remaining),
                layouts,
                pointers,
            )
        };
        let axes = [axis(0)?, axis(1)?, axis(2)?];
        if remaining != 1 {
            return Err(base.bad("histogram cell count differs from its axis product"));
        }
        let bars = base.take(4)?.try_into().unwrap();
        let statistics = doubles(base)?;
        let contour = read_array(base, budget)?;
        let sumw2 = read_array(base, budget)?;
        if !sumw2.as_slice().is_empty() && sumw2.as_slice().len() != cells {
            return Err(base.bad("histogram squared-error array differs from its cell count"));
        }
        let options = Values::copy_from(base.string()?, budget)?;
        let functions = TList::read_plot(base, budget, pointers)?;
        if layout.th1 >= 4 && (base.count()? != 0 || base.u8()? != 0) {
            return Err(base.unsupported("histogram fill buffer"));
        }
        let error_option = if layout.th1 >= 7 { base.u32()? } else { 0 };
        // TH1 through v7 uses the global policy. kNeutral preserves that behavior in v8.
        let stat_overflows = if layout.th1 >= 8 { base.u32()? } else { 2 };
        if error_option > 2 || stat_overflows > 2 {
            return Err(base.unsupported("histogram error or overflow statistics mode"));
        }
        Ok((
            Header {
                named,
                axes,
                dimension: Dimension::One,
                sumw2,
                contour,
                style,
                bars,
                statistics,
                options,
                functions,
                error_option,
                stat_overflows,
            },
            cells,
        ))
    }

    fn read_bins(
        object: &mut Wire<'_>,
        budget: &MemoryBudget,
        header: Header,
        cells: usize,
    ) -> Result<Self, Error>
    where
        T: Storage,
    {
        let bins = read_array(object, budget)?;
        if bins.as_slice().len() != cells {
            return Err(object.bad("histogram bin array differs from its cell count"));
        }
        Ok(Self { bins, header })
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
        self.style.write(encoder)?;
        encoder.u32(cells as u32)?;
        for axis in &self.axes {
            axis.write(encoder)?;
        }
        encoder.bytes(&self.bars)?;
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

impl Axis {
    fn read(
        wire: &mut Wire<'_>,
        budget: &MemoryBudget,
        remaining_cells: Option<&mut usize>,
        layouts: &Layouts,
        pointers: &mut Pointers,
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
        let mut display = [0; 11];
        display[..8].copy_from_slice(wire.take(8)?);
        if layout.bits2 {
            display[8..10].copy_from_slice(wire.take(2)?);
        }
        display[10] = wire.u8()?;
        if display[10] > 1 {
            return Err(wire.bad("invalid histogram axis time-display flag"));
        }
        let time_format = Values::copy_from(wire.string()?, budget)?;
        let labels = if layout.labels {
            super::labels::Labels::read(&mut wire, budget, pointers, bins)?
        } else {
            None
        };
        if layout.modified_labels && wire.u32()? != 0 {
            return Err(wire.unsupported("histogram axis label display overrides"));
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
            labels,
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
        if let Some(labels) = &self.labels {
            labels.write(encoder)?;
        } else {
            encoder.u32(0)?;
        }
        encoder.u32(0)?;
        encoder.end_frame(frame)
    }
}

pub(super) fn read_array<T: Storage>(
    wire: &mut Wire<'_>,
    budget: &MemoryBudget,
) -> Result<Values<T>, Error> {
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

pub(super) fn write_array<W: Write + Seek>(
    encoder: &mut Encoder<'_, W>,
    values: &[f64],
) -> io::Result<()> {
    encoder.u32(values.len() as u32)?;
    for &value in values {
        encoder.u64(value.to_bits())?;
    }
    Ok(())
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
    pub(in crate::objects) fn validate(&self) -> Result<(), Error> {
        self.header.functions.validate()
    }
    pub(in crate::objects) fn visit_declarations(
        &self,
        visit: &mut dyn FnMut(&'static Class) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.header.axes.iter().any(|axis| axis.labels.is_some()) {
            super::labels::declarations(visit)?;
        }
        self.header.functions.visit(visit)?;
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
        plots::read(
            directory,
            key,
            Self::CLASS,
            Layouts::qualify::<T, D>,
            Self::parse,
        )
    }

    fn bind<'a>(
        &'a self,
        _budget: &MemoryBudget,
        _registry: &EncoderRegistry,
    ) -> Result<BoundObject<'a>, Error> {
        self.functions().validate()?;
        Ok(BoundObject::bind_histogram(self.view()))
    }
}

impl<T, const D: usize> Histogram<T, D> {
    /// Attached functions and drawing objects in ROOT order.
    pub fn functions(&self) -> &TList {
        &self.header.functions
    }
    pub fn with_functions(mut self, functions: TList) -> Self {
        self.header.functions = functions;
        self
    }
    pub(in crate::objects) fn view(&self) -> View<'_>
    where
        T: Storage,
        Self: Specification,
    {
        View {
            class: Self::DECLARATION,
            array: T::ARRAY,
            header: &self.header,
            bins: T::slice(self.bins.as_slice()),
        }
    }
}

/// The TH2 base of a polygon histogram has no dense TArray suffix.
pub(in crate::objects) struct PolygonHeader {
    header: Header,
    pub cells: usize,
}
impl PolygonHeader {
    pub fn read(
        wire: &mut Wire<'_>,
        budget: &MemoryBudget,
        pointers: &mut Pointers,
    ) -> Result<Self, Error> {
        let layouts = pointers
            .catalog
            .as_ref()
            .and_then(Layouts::polygon)
            .ok_or_else(|| wire.unsupported("TH2Poly base dictionaries"))?;
        let mut th2 = wire.frame(5)?;
        let mut base = th2.frame(8)?;
        let layout = layouts::Base {
            th1: 8,
            wrapper: Some(5),
            style: 2,
            marker: 3,
        };
        let (mut header, cells) =
            Histogram::<f64, 2>::read_header(&mut base, budget, &layouts, pointers, layout, None)?;
        base.finish()?;
        header.dimension = Histogram::<f64, 2>::dimension(&mut th2, layout.wrapper)?;
        th2.finish()?;
        Ok(Self { header, cells })
    }
    pub fn name(&self) -> &[u8] {
        self.header.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.header.named.title.as_slice()
    }
    pub fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        self.header.write(self.cells, e)
    }
    pub fn declarations(
        &self,
        class: &'static Class,
        visit: &mut dyn FnMut(&'static Class) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.header.axes.iter().any(|axis| axis.labels.is_some()) {
            super::labels::declarations(visit)?;
        }
        self.header.functions.visit(visit)?;
        layouts::declarations(class, f64::ARRAY, &self.header.dimension, visit)
    }
}
