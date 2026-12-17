//! Ordered ROOT point series with no, symmetric or asymmetric uncertainties.
mod layouts;
use super::declaration::Class;
use super::histogram::TH1F;
use super::plots::{self, Name, Pointers, Style, Values};
use super::{BoundObject, NamedObject, codec};
use super::{TList, native::Model};
use crate::io::ByteSource;
use crate::resources::BudgetArray;
use crate::wire::{Encoder, Wire};
use crate::{Directory, EncoderRegistry, Error, ErrorKind, KeyDescriptor, MemoryBudget};
use layouts::{GRAPH, Layout, Specification};
use std::io::{self, Seek, Write};

/// A ROOT point series. Use the ROOT aliases to select its error arrays.
/// Point order, duplicate X coordinates and stored drawing properties survive a copy.
pub struct Graph<const E: usize> {
    data: Data,
    errors: [Values<f64>; E],
}

/// An ordered graph of X and Y coordinates.
pub type TGraph = Graph<0>;
/// A graph with symmetric X and Y errors.
pub type TGraphErrors = Graph<2>;
/// A graph with separate low and high X and Y errors.
pub type TGraphAsymmErrors = Graph<4>;

struct Data {
    named: Name,
    style: Style,
    x: Values<f64>,
    y: Values<f64>,
    functions: Option<TList>,
    axes: Option<TH1F>,
    limits: [f64; 2],
    options: Values<u8>,
}

impl TGraph {
    /// Build a graph from equally sized X and Y arrays.
    pub fn new(x: impl AsRef<[f64]>, y: impl AsRef<[f64]>) -> Result<Self, Error> {
        Self::build(x.as_ref(), y.as_ref(), [])
    }
}

impl TGraphErrors {
    /// Build a graph with one X and Y uncertainty per point.
    pub fn new(
        x: impl AsRef<[f64]>,
        y: impl AsRef<[f64]>,
        ex: impl AsRef<[f64]>,
        ey: impl AsRef<[f64]>,
    ) -> Result<Self, Error> {
        Self::build(x.as_ref(), y.as_ref(), [ex.as_ref(), ey.as_ref()])
    }
    pub fn x_errors(&self) -> &[f64] {
        self.errors[0].as_slice()
    }
    pub fn y_errors(&self) -> &[f64] {
        self.errors[1].as_slice()
    }
}

impl TGraphAsymmErrors {
    /// Supply the X and Y coordinates, then low and high errors for X, then Y.
    pub fn new(
        x: impl AsRef<[f64]>,
        y: impl AsRef<[f64]>,
        x_low: impl AsRef<[f64]>,
        x_high: impl AsRef<[f64]>,
        y_low: impl AsRef<[f64]>,
        y_high: impl AsRef<[f64]>,
    ) -> Result<Self, Error> {
        Self::build(
            x.as_ref(),
            y.as_ref(),
            [
                x_low.as_ref(),
                x_high.as_ref(),
                y_low.as_ref(),
                y_high.as_ref(),
            ],
        )
    }
    pub fn x_errors_low(&self) -> &[f64] {
        self.errors[0].as_slice()
    }
    pub fn x_errors_high(&self) -> &[f64] {
        self.errors[1].as_slice()
    }
    pub fn y_errors_low(&self) -> &[f64] {
        self.errors[2].as_slice()
    }
    pub fn y_errors_high(&self) -> &[f64] {
        self.errors[3].as_slice()
    }
}

impl<const E: usize> Graph<E> {
    fn build(x: &[f64], y: &[f64], errors: [&[f64]; E]) -> Result<Self, Error> {
        if x.len() > i32::MAX as usize
            || x.len() != y.len()
            || errors.iter().any(|a| a.len() != x.len())
        {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "inconsistent graph array lengths",
            ));
        }
        let mut named = Name::new(b"Graph");
        named.properties.status_bits = 1 << 10; // TGraph::kClipFrame
        Ok(Self {
            data: Data {
                named,
                style: Style::graph(),
                x: Values::Owned(x.to_vec()),
                y: Values::Owned(y.to_vec()),
                functions: Some(TList::default()),
                axes: None,
                limits: [-1111.; 2],
                options: Values::Owned(Vec::new()),
            },
            errors: errors.map(|values| Values::Owned(values.to_vec())),
        })
    }

    pub fn with_name_title(mut self, name: impl AsRef<[u8]>, title: impl AsRef<[u8]>) -> Self {
        self.data.named.name = Values::Owned(name.as_ref().to_vec());
        self.data.named.title = Values::Owned(title.as_ref().to_vec());
        self
    }
    pub fn name(&self) -> &[u8] {
        self.data.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.data.named.title.as_slice()
    }
    pub fn len(&self) -> usize {
        self.x().len()
    }
    pub fn is_empty(&self) -> bool {
        self.x().is_empty()
    }
    pub fn x(&self) -> &[f64] {
        self.data.x.as_slice()
    }
    pub fn y(&self) -> &[f64] {
        self.data.y.as_slice()
    }
    pub fn point(&self, index: usize) -> Option<(f64, f64)> {
        Some((*self.x().get(index)?, *self.y().get(index)?))
    }
    /// Iterate coordinates in storage order without sorting or merging points.
    pub fn points(&self) -> impl ExactSizeIterator<Item = (f64, f64)> + '_ {
        self.x().iter().copied().zip(self.y().iter().copied())
    }
    /// Attached functions and drawing objects in ROOT order.
    pub fn functions(&self) -> Option<&TList> {
        self.data.functions.as_ref()
    }
    pub fn with_functions(mut self, functions: TList) -> Self {
        self.data.functions = Some(functions);
        self
    }
    /// Histogram used to draw the axes, when persisted by ROOT.
    pub fn axis_histogram(&self) -> Option<&TH1F> {
        self.data.axes.as_ref()
    }
    pub fn with_axis_histogram(mut self, axes: TH1F) -> Self {
        self.data.axes = Some(axes);
        self
    }
    /// Explicit lower and upper plotting limits. ROOT computes missing limits.
    pub fn y_limits(&self) -> [Option<f64>; 2] {
        self.data.limits.map(|v| (v != -1111.).then_some(v))
    }
}

fn read_series(wire: &mut Wire<'_>, n: usize, budget: &MemoryBudget) -> Result<Values<f64>, Error> {
    let start = wire.numeric_array(n, 8)?;
    let mut data = BudgetArray::filled(budget, n, 0., wire.origin())?;
    for (value, bytes) in data
        .as_mut_slice()
        .iter_mut()
        .zip(wire.bytes[start..wire.at].as_chunks::<8>().0)
    {
        *value = f64::from_be_bytes(*bytes);
    }
    Ok(Values::Loaded(data))
}

impl Data {
    fn read(
        wire: &mut Wire<'_>,
        budget: &MemoryBudget,
        layout: &Layout,
        pointers: &mut Pointers,
    ) -> Result<Self, Error> {
        let (version, mut base) = wire.frame_any()?;
        let marker = layout
            .marker(version)
            .ok_or_else(|| base.unsupported("unqualified TGraph base version"))?;
        let named = Name::read(&mut base, budget)?;
        let style = Style::read(&mut base, 2, marker)?;
        let n = base.count()?;
        let x = read_series(&mut base, n, budget)?;
        let y = read_series(&mut base, n, budget)?;
        let functions = if let Some(mut body) = pointers.next(&mut base, budget, b"TList")? {
            let list = TList::read_plot(&mut body, budget, pointers)?;
            body.finish()?;
            Some(list)
        } else {
            None
        };
        let axes = if let Some(mut body) = pointers.next(&mut base, budget, b"TH1F")? {
            let layouts = layout
                .axes
                .as_ref()
                .ok_or_else(|| body.unsupported("unqualified graph axis histogram"))?;
            let axes = TH1F::parse(&mut body, budget, layouts, pointers)?;
            body.finish()?;
            Some(axes)
        } else {
            None
        };
        let limits = plots::doubles(&mut base)?;
        let options = if version == 5 {
            Values::copy_from(base.string()?, budget)?
        } else {
            Values::Owned(Vec::new())
        };
        base.finish()?;
        Ok(Self {
            named,
            style,
            x,
            y,
            functions,
            axes,
            limits,
            options,
        })
    }
}

impl<const E: usize> NamedObject for Graph<E> where Self: Specification {}
impl<const E: usize> codec::Codec for Graph<E>
where
    Self: Specification,
{
    const CLASS: &'static [u8] = Self::CLASS_INFO.name;
    fn read<S: ByteSource>(
        directory: &Directory<'_, S>,
        key: &KeyDescriptor<'_>,
    ) -> Result<Self, Error> {
        plots::read(
            directory,
            key,
            Self::CLASS,
            Layout::qualify::<Self>,
            Self::parse,
        )
    }

    fn bind<'a>(&'a self, _: &MemoryBudget, _: &EncoderRegistry) -> Result<BoundObject<'a>, Error> {
        self.view().validate()?;
        Ok(BoundObject::bind_graph(self.view()))
    }
}

#[allow(private_bounds)]
impl<const E: usize> Graph<E>
where
    Self: Specification,
{
    fn parse(
        wire: &mut Wire<'_>,
        budget: &MemoryBudget,
        layout: &Layout,
        pointers: &mut Pointers,
    ) -> Result<Self, Error> {
        let mut outer = if E == 0 { None } else { Some(wire.frame(3)?) };
        let body = outer.as_mut().unwrap_or(wire);
        let data = Data::read(body, budget, layout, pointers)?;
        let mut errors = std::array::from_fn(|_| Values::Owned(Vec::new()));
        for column in &mut errors {
            *column = read_series(body, data.x.as_slice().len(), budget)?;
        }
        if let Some(outer) = outer {
            outer.finish()?;
        }
        Ok(Self { data, errors })
    }
    pub(super) fn embedded(
        wire: &mut Wire<'_>,
        budget: &MemoryBudget,
        pointers: &mut Pointers,
    ) -> Result<Self, Error> {
        let layout = pointers
            .catalog
            .as_ref()
            .and_then(Layout::qualify::<Self>)
            .ok_or_else(|| wire.unsupported("unqualified graph dictionary"))?;
        Self::parse(wire, budget, &layout, pointers)
    }
    pub(super) fn view(&self) -> View<'_> {
        View {
            class: Self::CLASS_INFO,
            data: &self.data,
            errors: &self.errors,
        }
    }
}

pub(super) struct View<'a> {
    pub class: &'static Class,
    data: &'a Data,
    errors: &'a [Values<f64>],
}

fn write_series<W: Write + Seek>(e: &mut Encoder<'_, W>, values: &[f64]) -> io::Result<()> {
    e.u8(u8::from(!values.is_empty()))?;
    for value in values {
        e.u64(value.to_bits())?;
    }
    Ok(())
}

impl View<'_> {
    pub(in crate::objects) fn validate(&self) -> Result<(), Error> {
        if let Some(functions) = &self.data.functions {
            functions.validate()?;
        }
        if let Some(axes) = &self.data.axes {
            axes.functions().validate()?;
        }
        Ok(())
    }
    pub fn visit_declarations(
        &self,
        visit: &mut dyn FnMut(&'static Class) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if !self.errors.is_empty() {
            visit(self.class)?;
        }
        visit(&GRAPH)?;
        if let Some(functions) = &self.data.functions {
            functions.visit(visit)?;
        }
        if let Some(axes) = &self.data.axes {
            axes.view().visit_declarations(visit)?;
        }
        Ok(())
    }

    pub fn emit<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let outer = if self.errors.is_empty() {
            None
        } else {
            Some(e.begin_frame(3)?)
        };
        let base = e.begin_frame(5)?;
        let data = self.data;
        data.named.write(e)?;
        data.style.write(e)?;
        e.u32(data.x.as_slice().len() as u32)?;
        write_series(e, data.x.as_slice())?;
        write_series(e, data.y.as_slice())?;
        if let Some(functions) = &data.functions {
            let (object, _) = e.object(b"TList")?;
            functions.write(e)?;
            e.end_frame(object)?;
        } else {
            e.u32(0)?;
        }
        if let Some(axes) = &data.axes {
            let (object, _) = e.object(b"TH1F")?;
            axes.view().emit(e)?;
            e.end_frame(object)?;
        } else {
            e.u32(0)?;
        }
        for limit in data.limits {
            e.u64(limit.to_bits())?;
        }
        e.string(data.options.as_slice())?;
        e.end_frame(base)?;
        if let Some(outer) = outer {
            for column in self.errors {
                write_series(e, column.as_slice())?;
            }
            e.end_frame(outer)?;
        }
        Ok(())
    }
}
