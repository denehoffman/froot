use super::{BoundObject, NamedObject, codec};
use crate::io::ByteSource;
use crate::resources::BudgetArray;
use crate::wire::Wire;
use crate::writer::{
    encode::Encoder,
    metadata::histogram::{self, QUALIFIED_BASE_CLASSES, TH1D},
};
use crate::{Directory, EncoderRegistry, Error, ErrorKind, KeyDescriptor, MemoryBudget};
use std::io::{self, Seek, Write};

/// A one-dimensional ROOT `TH1D` histogram with owned bin and axis data.
/// The payload name and title are independent of its directory key.
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use froot::Th1D;
///
/// let input = froot::open("run.root")?;
/// let histogram = input.directory("plots")?.object::<Th1D>("pt")?;
/// let selected = Th1D::from_bins([0.0, 1.0, 2.5], [3.0, 8.0])?
///     .with_name_title("selected", "Selected events")
///     .with_x_title("pT");
/// let mut output = froot::create("histograms.root")?;
/// let mut plots = output.create_directory("plots")?;
/// plots.write_object("pt", &histogram)?;
/// plots.write_object("selected", &selected)?;
/// output.finish()?;
/// # Ok(())
/// # }
/// ```
pub struct Th1D {
    named: Name,
    axes: [Axis; 3],
    bins: Values<f64>,
    sumw2: Values<f64>,
    contour: Values<f64>,
    style: Style,
    statistics: [f64; 8],
    options: Values<u8>,
    functions: EmptyList,
    error_option: u32,
    stat_overflows: u32,
}

enum Values<T> {
    Owned(Vec<T>),
    Loaded(BudgetArray<T>),
}

impl<T> Values<T> {
    fn as_slice(&self) -> &[T] {
        match self {
            Self::Owned(values) => values,
            Self::Loaded(values) => values.as_slice(),
        }
    }

    fn as_mut_slice(&mut self) -> &mut [T] {
        match self {
            Self::Owned(values) => values,
            Self::Loaded(values) => values.as_mut_slice(),
        }
    }
}

impl<T: Copy> Values<T> {
    fn copy_from(values: &[T], budget: &MemoryBudget) -> Result<Self, Error> {
        let Some(&first) = values.first() else {
            return Ok(Self::Owned(Vec::new()));
        };
        let mut data = BudgetArray::filled(budget, values.len(), first, 0)?;
        data.as_mut_slice().copy_from_slice(values);
        Ok(Self::Loaded(data))
    }
}

#[derive(Default)]
struct ObjectProperties {
    id: u32,
    bits: u32,
}

impl ObjectProperties {
    fn read(wire: &mut Wire<'_>) -> Result<Self, Error> {
        let (id, bits) = wire.tobject_status()?;
        Ok(Self {
            id,
            bits: bits & !((1 << 24) | (1 << 25)),
        })
    }

    fn write<W: Write + Seek>(&self, encoder: &mut Encoder<'_, W>) -> io::Result<()> {
        encoder.u16(1)?;
        encoder.u32(self.id)?;
        encoder.u32(self.bits)
    }
}

struct Name {
    properties: ObjectProperties,
    name: Values<u8>,
    title: Values<u8>,
}

impl Name {
    fn new(name: &[u8]) -> Self {
        Self {
            properties: ObjectProperties::default(),
            name: Values::Owned(name.to_vec()),
            title: Values::Owned(Vec::new()),
        }
    }

    fn read(wire: &mut Wire<'_>, budget: &MemoryBudget) -> Result<Self, Error> {
        let mut wire = wire.frame(1)?;
        let properties = ObjectProperties::read(&mut wire)?;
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
        self.properties.write(encoder)?;
        encoder.string(self.name.as_slice())?;
        encoder.string(self.title.as_slice())?;
        encoder.end_frame(start)
    }
}

struct Axis {
    named: Name,
    bins: usize,
    bounds: [f64; 2],
    edges: Values<f64>,
    uniform: bool,
    appearance: [u8; 34],
    display: [u8; 11],
    time_format: Values<u8>,
}

// ROOT default axis divisions, colors, fonts, label and title sizing,
// offsets, and tick length, in the TAttAxis v4 wire order.
const AXIS_APPEARANCE: [u8; 34] = [
    0, 0, 1, 254, 0, 1, 0, 1, 0, 42, 0x3b, 0xa3, 0xd7, 0x0a, 0x3d, 0x0f, 0x5c, 0x29, 0x3c, 0xf5,
    0xc2, 0x8f, 0x3f, 0x80, 0, 0, 0x3d, 0x0f, 0x5c, 0x29, 0, 1, 0, 42,
];

impl Axis {
    fn new(name: &[u8], edges: Vec<f64>, uniform: bool) -> Self {
        Self {
            named: Name::new(name),
            bins: edges.len() - 1,
            bounds: [edges[0], edges[edges.len() - 1]],
            edges: Values::Owned(edges),
            uniform,
            appearance: AXIS_APPEARANCE,
            display: [0; 11],
            time_format: Values::Owned(Vec::new()),
        }
    }

    fn read(
        wire: &mut Wire<'_>,
        budget: &MemoryBudget,
        x_bins: Option<usize>,
    ) -> Result<Self, Error> {
        let mut wire = wire.frame(10)?;
        let named = Name::read(&mut wire, budget)?;
        let appearance = read_frame(&mut wire, 4)?;
        let bins = wire.count()?;
        let min = f64::from_bits(wire.u64()?);
        let max = f64::from_bits(wire.u64()?);
        let mut edges = read_array(&mut wire, budget)?;
        let uniform = edges.as_slice().is_empty();
        if !valid_bounds(bins, min, max) || x_bins.is_some_and(|count| count != bins) {
            return Err(wire.bad("invalid histogram axis range or bin count"));
        }
        if uniform {
            if !(max - min).is_finite() {
                return Err(wire.bad("unresolvable histogram bin width"));
            }
            // Only the X edges are exposed as a slice. Uniform display axes
            // need their ordered endpoints and advertised bin count.
            if let Some(bins) = x_bins {
                let mut values = BudgetArray::filled(budget, bins + 1, 0., 0)?;
                fill_uniform(values.as_mut_slice(), min, max);
                edges = Values::Loaded(values);
            } else {
                edges = Values::copy_from(&[min, max], budget)?;
            }
        }
        let data = edges.as_slice();
        if ((!uniform || x_bins.is_some()) && data.len() != bins + 1)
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
        if wire.u32()? != 0 || wire.u32()? != 0 {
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

struct Style {
    line: [u8; 6],
    fill: [u8; 4],
    marker: [u8; 8],
    bars: [u8; 4],
}

impl Default for Style {
    fn default() -> Self {
        Self {
            line: [2, 90, 0, 1, 0, 1],
            fill: [0, 0, 3, 233],
            marker: [0, 1, 0, 1, 63, 128, 0, 0],
            bars: [0, 0, 3, 232],
        }
    }
}

struct EmptyList {
    properties: ObjectProperties,
    name: Values<u8>,
}

impl Default for EmptyList {
    fn default() -> Self {
        Self {
            properties: ObjectProperties {
                id: 0,
                bits: 0x4000,
            },
            name: Values::Owned(Vec::new()),
        }
    }
}

impl EmptyList {
    fn read(wire: &mut Wire<'_>, budget: &MemoryBudget) -> Result<Self, Error> {
        let mut wire = wire.frame(5)?;
        let properties = ObjectProperties::read(&mut wire)?;
        let name = Values::copy_from(wire.string()?, budget)?;
        if wire.count()? != 0 {
            return Err(wire.unsupported("histogram functions or attachments"));
        }
        wire.finish()?;
        Ok(Self { properties, name })
    }

    fn write<W: Write + Seek>(&self, encoder: &mut Encoder<'_, W>) -> io::Result<()> {
        let frame = encoder.begin_frame(5)?;
        self.properties.write(encoder)?;
        encoder.string(self.name.as_slice())?;
        encoder.u32(0)?;
        encoder.end_frame(frame)
    }
}

impl Th1D {
    /// Construct a histogram from strictly increasing finite bin edges and
    /// one content value per regular bin. The flow bins start at zero.
    /// Fill counts and aggregate statistics also start at zero.
    pub fn from_bins(edges: impl AsRef<[f64]>, contents: impl AsRef<[f64]>) -> Result<Self, Error> {
        let edges = edges.as_ref();
        let contents = contents.as_ref();
        if !valid_edges(edges) || edges.len() - 1 != contents.len() {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "invalid TH1D axis edges or bin count",
            ));
        }
        Ok(Self::new(
            Axis::new(b"xaxis", edges.to_vec(), false),
            contents,
        ))
    }

    /// Construct an evenly spaced histogram over a finite increasing range.
    pub fn from_regular_bins(
        min: f64,
        max: f64,
        contents: impl AsRef<[f64]>,
    ) -> Result<Self, Error> {
        let contents = contents.as_ref();
        if !valid_bounds(contents.len(), min, max) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "invalid regular TH1D binning",
            ));
        }
        let mut edges = vec![0.; contents.len() + 1];
        fill_uniform(&mut edges, min, max);
        if !valid_edges(&edges) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "unresolvable regular TH1D bin edges",
            ));
        }
        Ok(Self::new(Axis::new(b"xaxis", edges, true), contents))
    }

    fn new(xaxis: Axis, contents: &[f64]) -> Self {
        let mut bins = Vec::with_capacity(contents.len() + 2);
        bins.push(0.);
        bins.extend_from_slice(contents);
        bins.push(0.);
        Self {
            named: Name::new(b""),
            axes: [
                xaxis,
                Axis::new(b"yaxis", vec![0., 1.], true),
                Axis::new(b"zaxis", vec![0., 1.], true),
            ],
            bins: Values::Owned(bins),
            sumw2: Values::Owned(Vec::new()),
            contour: Values::Owned(Vec::new()),
            style: Style::default(),
            statistics: [0., 0., 0., 0., 0., -1111., -1111., 0.],
            options: Values::Owned(Vec::new()),
            functions: EmptyList::default(),
            error_option: 0,
            stat_overflows: 2,
        }
    }

    /// Set the histogram payload's name and title.
    pub fn with_name_title(mut self, name: impl AsRef<[u8]>, title: impl AsRef<[u8]>) -> Self {
        self.named.name = Values::Owned(name.as_ref().to_vec());
        self.named.title = Values::Owned(title.as_ref().to_vec());
        self
    }

    /// Set the X axis title.
    pub fn with_x_title(mut self, title: impl AsRef<[u8]>) -> Self {
        self.axes[0].named.title = Values::Owned(title.as_ref().to_vec());
        self
    }

    /// Set the underflow and overflow bin contents.
    pub fn with_flows(mut self, underflow: f64, overflow: f64) -> Self {
        let bins = self.bins.as_mut_slice();
        bins[0] = underflow;
        bins[bins.len() - 1] = overflow;
        self
    }

    /// Attach one nonnegative squared error per bin, including both flow bins.
    pub fn with_sumw2(mut self, values: impl AsRef<[f64]>) -> Result<Self, Error> {
        let values = values.as_ref();
        if values.len() != self.bins.as_slice().len()
            || values.iter().any(|value| !value.is_finite() || *value < 0.)
        {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "invalid TH1D per-bin squared errors",
            ));
        }
        self.sumw2 = Values::Owned(values.to_vec());
        Ok(self)
    }

    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.named.title.as_slice()
    }
    pub fn x_title(&self) -> &[u8] {
        self.axes[0].named.title.as_slice()
    }
    pub fn y_title(&self) -> &[u8] {
        self.axes[1].named.title.as_slice()
    }
    pub fn z_title(&self) -> &[u8] {
        self.axes[2].named.title.as_slice()
    }
    pub fn edges(&self) -> &[f64] {
        self.axes[0].edges.as_slice()
    }
    pub fn has_uniform_bins(&self) -> bool {
        self.axes[0].uniform
    }
    pub fn entries(&self) -> f64 {
        self.statistics[0]
    }

    /// Bin contents in ROOT bin order, starting with underflow and ending
    /// with overflow.
    pub fn with_flow_bins(&self) -> &[f64] {
        self.bins.as_slice()
    }

    /// Bin contents between the two flow bins.
    pub fn bins(&self) -> &[f64] {
        let bins = self.with_flow_bins();
        &bins[1..bins.len() - 1]
    }

    /// Stored squared errors in ROOT bin order. A histogram without an
    /// explicit `fSumw2` array has no stored per-bin squared errors.
    pub fn sumw2(&self) -> Option<&[f64]> {
        let values = self.sumw2.as_slice();
        (!values.is_empty()).then_some(values)
    }

    fn parse(
        wire: &mut Wire<'_>,
        budget: &MemoryBudget,
        versions: [bool; 2],
    ) -> Result<Self, Error> {
        let (version, mut object) = wire.frame_any()?;
        if !(version == 2 && versions[0] || version == 3 && versions[1]) {
            return Err(object.unsupported("unqualified TH1D frame version"));
        }
        let mut base = object.frame(8)?;
        let named = Name::read(&mut base, budget)?;
        let line = read_frame(&mut base, 2)?;
        let fill = read_frame(&mut base, 2)?;
        let (marker_version, mut marker_frame) = base.frame_any()?;
        if !matches!(marker_version, 2 | 3) {
            return Err(marker_frame.unsupported("TAttMarker version in TH1D"));
        }
        let marker = marker_frame.take(8)?.try_into().unwrap();
        marker_frame.finish()?;
        let cells = base.count()?;
        let x_bins = cells
            .checked_sub(2)
            .filter(|&bins| bins != 0)
            .ok_or_else(|| base.bad("invalid TH1D cell count"))?;
        if cells.checked_mul(8).and_then(|bytes| bytes.checked_add(4)) != Some(object.remaining()) {
            return Err(object.bad("TH1D cell count differs from its bin array extent"));
        }
        let axes = [
            Axis::read(&mut base, budget, Some(x_bins))?,
            Axis::read(&mut base, budget, None)?,
            Axis::read(&mut base, budget, None)?,
        ];
        let bars = base.take(4)?.try_into().unwrap();
        let mut statistics = [0.; 8];
        for value in &mut statistics {
            *value = f64::from_bits(base.u64()?);
        }
        let contour = read_array(&mut base, budget)?;
        let sumw2 = read_array(&mut base, budget)?;
        if !sumw2.as_slice().is_empty() && sumw2.as_slice().len() != cells {
            return Err(base.bad("TH1D squared-error array differs from its cell count"));
        }
        let options = Values::copy_from(base.string()?, budget)?;
        let functions = EmptyList::read(&mut base, budget)?;
        if base.count()? != 0 || base.u8()? != 0 {
            return Err(base.unsupported("histogram fill buffer"));
        }
        let error_option = base.u32()?;
        let stat_overflows = base.u32()?;
        if error_option > 2 || stat_overflows > 2 {
            return Err(base.unsupported("histogram error or overflow statistics mode"));
        }
        base.finish()?;
        let bins = read_array(&mut object, budget)?;
        if bins.as_slice().len() != cells {
            return Err(object.bad("TH1D bin array differs from its cell count"));
        }
        object.finish()?;
        Ok(Self {
            named,
            axes,
            bins,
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
        })
    }

    pub(in crate::writer) fn emit<W: Write + Seek>(
        &self,
        encoder: &mut Encoder<'_, W>,
    ) -> io::Result<()> {
        let histogram = encoder.begin_frame(3)?;
        let base = encoder.begin_frame(8)?;
        self.named.write(encoder)?;
        write_frame(encoder, 2, &self.style.line)?;
        write_frame(encoder, 2, &self.style.fill)?;
        write_frame(encoder, 3, &self.style.marker)?;
        encoder.u32(self.with_flow_bins().len() as u32)?;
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
        encoder.end_frame(base)?;
        write_array(encoder, self.bins.as_slice())?;
        encoder.end_frame(histogram)
    }
}

fn valid_bounds(bins: usize, min: f64, max: f64) -> bool {
    (1..=(i32::MAX as usize - 2)).contains(&bins) && min.is_finite() && max.is_finite() && min < max
}

fn valid_edges(edges: &[f64]) -> bool {
    edges.len() >= 2
        && edges.len() < i32::MAX as usize
        && edges.iter().all(|value| value.is_finite())
        && edges.windows(2).all(|pair| pair[0] < pair[1])
}

fn fill_uniform(edges: &mut [f64], min: f64, max: f64) {
    let count = edges.len() - 1;
    let width = (max - min) / count as f64;
    edges[0] = min;
    for (i, edge) in edges[..count].iter_mut().enumerate().skip(1) {
        *edge = min + width * i as f64;
    }
    edges[count] = max;
}

fn read_array(wire: &mut Wire<'_>, budget: &MemoryBudget) -> Result<Values<f64>, Error> {
    let len = wire.count()?;
    let extent = len
        .checked_mul(8)
        .ok_or_else(|| wire.bad("invalid histogram array extent"))?;
    let bytes = wire.take(extent)?;
    let mut values = BudgetArray::filled(budget, len, 0., 0)?;
    let (words, _) = bytes.as_chunks::<8>();
    for (slot, word) in values.as_mut_slice().iter_mut().zip(words) {
        *slot = f64::from_be_bytes(*word);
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

impl NamedObject for Th1D {}

impl codec::Codec for Th1D {
    const CLASS: &'static [u8] = b"TH1D";

    fn read<S: ByteSource>(
        directory: &Directory<'_, S>,
        key: &KeyDescriptor<'_>,
    ) -> Result<Self, Error> {
        let (catalog, budget) = directory.named_object_context()?;
        let dictionary_error = || {
            Error::new(
                ErrorKind::Unsupported,
                "unqualified TH1D class dictionary",
                key.offset(),
                0,
            )
        };
        let versions = [2, 3].map(|version| {
            catalog
                .resolve(b"TH1D", Some(version))
                .is_ok_and(|source| histogram::qualified(&source, &TH1D))
        });
        if !versions.into_iter().any(|qualified| qualified) {
            return Err(dictionary_error());
        }
        for class in QUALIFIED_BASE_CLASSES {
            let source = catalog.resolve(class.name, Some(class.version as u16))?;
            if !histogram::qualified(&source, class) {
                return Err(dictionary_error());
            }
        }
        drop(catalog);
        let payload = directory.named_object_payload(key, Self::CLASS)?;
        let mut wire = Wire::new(
            payload.as_slice(),
            key.offset() + u64::from(key.key_bytes()),
        )
        .in_compressed_unit(key.compressed_extent());
        let histogram = Self::parse(&mut wire, &budget, versions)?;
        wire.finish()?;
        Ok(histogram)
    }

    fn bind<'a>(
        &'a self,
        _budget: &MemoryBudget,
        _registry: &EncoderRegistry,
    ) -> Result<BoundObject<'a>, Error> {
        Ok(BoundObject::bind_histogram(self))
    }
}
