//! Composite plot classes use the same graph and histogram decoders as keys.
use super::*;
use crate::objects::plots::{Name, doubles};
use crate::wire::Pointer;
use crate::{TGraph, TH1D, TH1F, TH2F};

mod multi_errors;
pub use multi_errors::TGraphMultiErrors;

pub(super) fn load_pointer<T: Model>(
    w: &mut Wire<'_>,
    input: &mut Input,
) -> Result<Option<T>, Error> {
    let Some(mut body) = input.pointers.next(w, &input.budget, T::NAME)? else {
        return Ok(None);
    };
    let value = input.nested(&mut body, T::read)?;
    body.finish()?;
    Ok(Some(value))
}

pub(super) fn pointer<T: Model, W: Write + Seek>(
    value: &Option<T>,
    e: &mut Encoder<'_, W>,
) -> io::Result<()> {
    let Some(value) = value else {
        return e.u32(0);
    };
    let (at, _) = e.object(T::NAME)?;
    value.write(e)?;
    e.end_frame(at)
}

fn read_array<T: Word>(w: &mut Wire<'_>, n: usize, input: &Input) -> Result<Values<T>, Error> {
    arrays::presence(w, n)?;
    read_words(w, n, input)
}

fn write_array<T: Word, W: Write + Seek>(
    values: &Values<T>,
    e: &mut Encoder<'_, W>,
) -> io::Result<()> {
    e.u8(u8::from(!values.as_slice().is_empty()))?;
    for &value in values.as_slice() {
        value.encode(e)?;
    }
    Ok(())
}

struct Attributes {
    named: Name,
    line: TAttLine,
    fill: TAttFill,
    marker: TAttMarker,
}
impl Attributes {
    fn new(name: impl AsRef<[u8]>) -> Self {
        Self {
            named: Name::new(name.as_ref()),
            line: TAttLine {
                color: 1,
                style: 1,
                width: 1,
            },
            fill: TAttFill {
                color: 19,
                style: 1001,
            },
            marker: TAttMarker {
                color: 1,
                style: 1,
                size: 1.,
            },
        }
    }
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        Ok(Self {
            named: Name::read(w, &input.budget)?,
            line: TAttLine::read(w, input)?,
            fill: TAttFill::read(w, input)?,
            marker: TAttMarker::read(w, input)?,
        })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        self.named.write(e)?;
        self.line.write(e)?;
        self.fill.write(e)?;
        self.marker.write(e)
    }
}

/// Several graphs drawn on common axes, with per-graph drawing options.
pub struct TMultiGraph {
    named: Name,
    graphs: Option<TList>,
    functions: Option<TList>,
    axes: Option<Member<TH1F>>,
    pub maximum: f64,
    pub minimum: f64,
}
impl TMultiGraph {
    pub fn new(name: impl AsRef<[u8]>, graphs: TList) -> Result<Self, Error> {
        if !valid_graphs(&graphs) {
            return Err(invalid("expected graphs in TMultiGraph"));
        }
        Ok(Self {
            named: Name::new(name.as_ref()),
            graphs: Some(graphs),
            functions: None,
            axes: None,
            maximum: -1111.,
            minimum: -1111.,
        })
    }
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.named.title.as_slice()
    }
    pub fn graphs(&self) -> Option<&TList> {
        self.graphs.as_ref()
    }
    pub fn functions(&self) -> Option<&TList> {
        self.functions.as_ref()
    }
    pub fn axis_histogram(&self) -> Option<&TH1F> {
        self.axes.as_deref()
    }
}

fn valid_graphs(list: &TList) -> bool {
    list.entries().all(|(value, _)| {
        matches!(
            value,
            Some(
                CollectionValue::TGraph(_)
                    | CollectionValue::TGraphErrors(_)
                    | CollectionValue::TGraphAsymmErrors(_)
                    | CollectionValue::TGraphMultiErrors(_)
            )
        )
    })
}

impl Model for TMultiGraph {
    const NEEDS_CATALOG: bool = true;
    const NAME: &'static [u8] = b"TMultiGraph";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(2)?;
        let named = Name::read(&mut b, &input.budget)?;
        let graphs = load_pointer(&mut b, input)?;
        if graphs.as_ref().is_some_and(|list| !valid_graphs(list)) {
            return Err(b.unsupported("TMultiGraph member class"));
        }
        let functions = load_pointer(&mut b, input)?;
        let axes = load_pointer(&mut b, input)?;
        let [maximum, minimum] = doubles(&mut b)?;
        b.finish()?;
        Ok(Self {
            named,
            graphs,
            functions,
            axes,
            maximum,
            minimum,
        })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let frame = e.begin_frame(2)?;
        self.named.write(e)?;
        pointer(&self.graphs, e)?;
        pointer(&self.functions, e)?;
        pointer(&self.axes, e)?;
        self.maximum.encode(e)?;
        self.minimum.encode(e)?;
        e.end_frame(frame)
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        v(dictionary(Self::NAME))?;
        for list in [&self.graphs, &self.functions].into_iter().flatten() {
            list.visit(v)?;
        }
        if let Some(axes) = &self.axes {
            axes.visit(v)?;
        }
        Ok(())
    }
}

/// Coordinates with independent marker color and size arrays.
pub struct TScatter {
    attributes: Attributes,
    axes: Option<Member<TH2F>>,
    graph: Option<Member<TGraph>>,
    count: usize,
    colors: Option<Values<f64>>,
    sizes: Option<Values<f64>>,
    pub max_marker_size: f64,
    pub min_marker_size: f64,
    pub margin: f64,
}

impl TScatter {
    pub fn new(
        graph: TGraph,
        colors: Option<Vec<f64>>,
        sizes: Option<Vec<f64>>,
    ) -> Result<Self, Error> {
        let count = graph.len();
        if [&colors, &sizes]
            .into_iter()
            .flatten()
            .any(|v| v.len() != count)
        {
            return Err(invalid("wrong scatter array length"));
        }
        Ok(Self {
            attributes: Attributes::new([]),
            count,
            axes: None,
            graph: Some(Member::new(graph)),
            colors: colors.map(Values::Owned),
            sizes: sizes.map(Values::Owned),
            max_marker_size: 5.,
            min_marker_size: 1.,
            margin: 0.1,
        })
    }
    pub fn graph(&self) -> Option<&TGraph> {
        self.graph.as_deref()
    }
    pub fn colors(&self) -> Option<&[f64]> {
        self.colors.as_ref().map(Values::as_slice)
    }
    pub fn sizes(&self) -> Option<&[f64]> {
        self.sizes.as_ref().map(Values::as_slice)
    }
    pub fn axis_histogram(&self) -> Option<&TH2F> {
        self.axes.as_deref()
    }
}
impl Model for TScatter {
    const NEEDS_CATALOG: bool = true;
    const NAME: &'static [u8] = b"TScatter";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(2)?;
        let attributes = Attributes::read(&mut b, input)?;
        let count = b.count()?;
        let axes = load_pointer(&mut b, input)?;
        let graph: Option<Member<TGraph>> = load_pointer(&mut b, input)?;
        if count != graph.as_ref().map_or(0, |g| g.len()) {
            return Err(b.bad("scatter coordinate count"));
        }
        let mut array = || match b.u8()? {
            0 => Ok(None),
            1 => read_words(&mut b, count, input).map(Some),
            _ => Err(b.bad("invalid scatter array presence flag")),
        };
        let colors = array()?;
        let sizes = array()?;
        let [max_marker_size, min_marker_size, margin] = doubles(&mut b)?;
        b.finish()?;
        Ok(Self {
            attributes,
            count,
            axes,
            graph,
            colors,
            sizes,
            max_marker_size,
            min_marker_size,
            margin,
        })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let frame = e.begin_frame(2)?;
        self.attributes.write(e)?;
        e.u32(self.count as u32)?;
        pointer(&self.axes, e)?;
        pointer(&self.graph, e)?;
        for values in [&self.colors, &self.sizes] {
            if let Some(values) = values {
                write_array(values, e)?;
            } else {
                e.u8(0)?;
            }
        }
        self.max_marker_size.encode(e)?;
        self.min_marker_size.encode(e)?;
        self.margin.encode(e)?;
        e.end_frame(frame)
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        v(dictionary(Self::NAME))?;
        if let Some(axes) = &self.axes {
            axes.visit(v)?;
        }
        if let Some(graph) = &self.graph {
            graph.visit(v)?;
        }
        Ok(())
    }
}

/// ROOT efficiency, retaining the passed and total histograms and Bayesian priors.
pub struct TEfficiency {
    attributes: Attributes,
    pub beta_alpha: f64,
    pub beta_beta: f64,
    priors: Values<[f64; 2]>,
    pub confidence_level: f64,
    functions: TList,
    passed: Option<CollectionValue>,
    pub statistic_option: i32,
    total: Option<CollectionValue>,
    pub weight: f64,
}

impl TEfficiency {
    /// Construct a one-dimensional efficiency from matching count histograms.
    pub fn new(name: impl AsRef<[u8]>, passed: TH1D, total: TH1D) -> Result<Self, Error> {
        if passed.edges() != total.edges()
            || passed
                .with_flow_bins()
                .iter()
                .zip(total.with_flow_bins())
                .any(|(&p, &t)| !p.is_finite() || !t.is_finite() || p < 0. || p > t)
        {
            return Err(invalid("inconsistent efficiency histograms"));
        }
        Ok(Self {
            attributes: Attributes::new(name),
            beta_alpha: 1.,
            beta_beta: 1.,
            priors: Values::Owned(Vec::new()),
            confidence_level: 0.682689492137,
            functions: TList::default(),
            passed: Some(passed.into()),
            statistic_option: 0,
            total: Some(total.into()),
            weight: 1.,
        })
    }
    pub fn name(&self) -> &[u8] {
        self.attributes.named.name.as_slice()
    }
    pub fn passed(&self) -> Option<&CollectionValue> {
        self.passed.as_ref()
    }
    pub fn total(&self) -> Option<&CollectionValue> {
        self.total.as_ref()
    }
    pub fn beta_bin_parameters(&self) -> &[[f64; 2]] {
        self.priors.as_slice()
    }
    pub fn functions(&self) -> &TList {
        &self.functions
    }
}

fn read_histogram(w: &mut Wire<'_>, input: &mut Input) -> Result<Option<CollectionValue>, Error> {
    match input.pointers.pointer(w, &input.budget)? {
        Pointer::Null => Ok(None),
        Pointer::Object { class, mut body } if matches!(class, [b'T', b'H', b'1'..=b'3', _]) => {
            let value = CollectionValue::read(class, &mut body, input)?;
            body.finish()?;
            Ok(Some(value))
        }
        _ => Err(w.unsupported("efficiency histogram pointer")),
    }
}

fn write_histogram<W: Write + Seek>(
    hist: &Option<CollectionValue>,
    e: &mut Encoder<'_, W>,
) -> io::Result<()> {
    if let Some(value) = hist {
        let (at, _) = e.object(value.class_name())?;
        value.write(e)?;
        e.end_frame(at)
    } else {
        e.u32(0)
    }
}

fn read_priors(w: &mut Wire<'_>, input: &Input) -> Result<Values<[f64; 2]>, Error> {
    let (version, mut b) = w.frame_any()?;
    let memberwise = match version {
        0x4009 | 0x400a => {
            if b.u16()? != 0 || b.u32()? != 0xd7bed2 {
                return Err(b.unsupported("efficiency beta pair layout"));
            }
            true
        }
        9 | 10 => false,
        _ => return Err(b.unsupported("efficiency beta vector version")),
    };
    let n = b.count()?;
    if n > b.remaining() / 16 {
        return Err(b.bad("truncated efficiency beta vector"));
    }
    let mut data = BudgetArray::filled(&input.budget, n, [0.; 2], w.origin())?;
    if memberwise {
        for i in 0..2 {
            for pair in data.as_mut_slice() {
                pair[i] = f64::from_bits(b.u64()?);
            }
        }
    } else {
        for pair in data.as_mut_slice() {
            *pair = doubles(&mut b)?;
        }
    }
    b.finish()?;
    Ok(Values::Loaded(data))
}

impl Model for TEfficiency {
    const NEEDS_CATALOG: bool = true;
    const NAME: &'static [u8] = b"TEfficiency";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(2)?;
        let attributes = Attributes::read(&mut b, input)?;
        let [beta_alpha, beta_beta] = doubles(&mut b)?;
        let priors = read_priors(&mut b, input)?;
        let [confidence_level] = doubles(&mut b)?;
        let functions = TList::read(&mut b, input)?;
        let passed = read_histogram(&mut b, input)?;
        let statistic_option = b.u32()? as i32;
        let total = read_histogram(&mut b, input)?;
        let [weight] = doubles(&mut b)?;
        b.finish()?;
        Ok(Self {
            attributes,
            beta_alpha,
            beta_beta,
            priors,
            confidence_level,
            functions,
            passed,
            statistic_option,
            total,
            weight,
        })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let at = e.begin_frame(2)?;
        self.attributes.write(e)?;
        self.beta_alpha.encode(e)?;
        self.beta_beta.encode(e)?;
        let vector = e.begin_frame(0x400a)?;
        e.u16(0)?;
        e.u32(0xd7bed2)?;
        e.u32(self.priors.as_slice().len() as u32)?;
        for i in 0..2 {
            for pair in self.priors.as_slice() {
                pair[i].encode(e)?;
            }
        }
        e.end_frame(vector)?;
        self.confidence_level.encode(e)?;
        self.functions.write(e)?;
        write_histogram(&self.passed, e)?;
        e.u32(self.statistic_option as u32)?;
        write_histogram(&self.total, e)?;
        self.weight.encode(e)?;
        e.end_frame(at)
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        v(dictionary(Self::NAME))?;
        self.functions.visit(v)?;
        for hist in [&self.passed, &self.total].into_iter().flatten() {
            hist.visit(v)?;
        }
        Ok(())
    }
}

/// The stored statistics, likelihood ratios and sort indices for a ROOT limit calculation.
pub struct TConfidenceLevel {
    pub object: TObject,
    pub data_total: i32,
    pub signal_total: f64,
    pub background_total: f64,
    pub data_statistic: f64,
    pub simulation_count: f64,
    pub three_sigma: f64,
    pub five_sigma: f64,
    background: Values<f64>,
    signal: Values<f64>,
    signal_ratios: Values<f64>,
    background_ratios: Values<f64>,
    signal_order: Values<i32>,
    background_order: Values<i32>,
}
impl TConfidenceLevel {
    pub fn background(&self) -> &[f64] {
        self.background.as_slice()
    }
    pub fn signal(&self) -> &[f64] {
        self.signal.as_slice()
    }
    pub fn background_ratios(&self) -> &[f64] {
        self.background_ratios.as_slice()
    }
    pub fn signal_ratios(&self) -> &[f64] {
        self.signal_ratios.as_slice()
    }
    pub fn background_order(&self) -> &[i32] {
        self.background_order.as_slice()
    }
    pub fn signal_order(&self) -> &[i32] {
        self.signal_order.as_slice()
    }
}
impl Model for TConfidenceLevel {
    const NAME: &'static [u8] = b"TConfidenceLevel";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(1)?;
        let object = TObject::read(&mut b, input)?;
        let n = b.count()?;
        let data_total = b.u32()? as i32;
        let [
            signal_total,
            background_total,
            data_statistic,
            simulation_count,
            three_sigma,
            five_sigma,
        ] = doubles(&mut b)?;
        let value = Self {
            object,
            data_total,
            signal_total,
            background_total,
            data_statistic,
            simulation_count,
            three_sigma,
            five_sigma,
            background: read_array(&mut b, n, input)?,
            signal: read_array(&mut b, n, input)?,
            signal_ratios: read_array(&mut b, n, input)?,
            background_ratios: read_array(&mut b, n, input)?,
            signal_order: read_array(&mut b, n, input)?,
            background_order: read_array(&mut b, n, input)?,
        };
        b.finish()?;
        Ok(value)
    }
    fn validate(&self) -> Result<(), Error> {
        self.object.validate()
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let start = e.begin_frame(1)?;
        self.object.write(e)?;
        e.u32(self.background().len() as u32)?;
        self.data_total.encode(e)?;
        for value in [
            self.signal_total,
            self.background_total,
            self.data_statistic,
            self.simulation_count,
            self.three_sigma,
            self.five_sigma,
        ] {
            value.encode(e)?;
        }
        write_array(&self.background, e)?;
        write_array(&self.signal, e)?;
        write_array(&self.signal_ratios, e)?;
        write_array(&self.background_ratios, e)?;
        write_array(&self.signal_order, e)?;
        write_array(&self.background_order, e)?;
        e.end_frame(start)
    }
}
