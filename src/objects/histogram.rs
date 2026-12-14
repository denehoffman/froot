//! Owned histogram contents, per-axis binning and regular-bin indexing.
mod layouts;
mod payload;

use super::UserInfoProperties;
use crate::resources::BudgetArray;
use crate::{Error, ErrorKind, MemoryBudget};
pub use layouts::*;
pub(super) use payload::View;

/// A dense ROOT histogram with native bin contents and double-precision axes.
/// Use ROOT names such as [`TH1D`], [`TH2F`] and [`TH3I`] to select
/// the bin type and dimension. X varies fastest, then Y, then Z.
/// Constructors take regular bins only. Flows, fill counts and sums start at zero.
/// The payload name and title are independent of its directory key.
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use froot::TH1D;
///
/// let input = froot::open("run.root")?;
/// let histogram = input.directory("plots")?.object::<TH1D>("pt")?;
/// let selected = TH1D::from_bins([0.0, 1.0, 2.5], [3.0, 8.0])?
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
pub struct Histogram<T, const D: usize> {
    header: Header,
    bins: Values<T>,
}

struct Header {
    named: Name,
    axes: [Axis; 3],
    dimension: Dimension,
    sumw2: Values<f64>,
    contour: Values<f64>,
    style: Style,
    statistics: [f64; 8],
    options: Values<u8>,
    functions: EmptyList,
    error_option: u32,
    stat_overflows: u32,
}

// The TH2 base stores a scale factor followed by three Y moments.
// TH3 derives directly from TH1 and stores seven Y/Z moments.
enum Dimension {
    One,
    Two([f64; 4]),
    Three([f64; 7]),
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

struct Name {
    properties: UserInfoProperties,
    name: Values<u8>,
    title: Values<u8>,
}

impl Name {
    fn new(name: &[u8]) -> Self {
        Self {
            properties: UserInfoProperties::default(),
            name: Values::Owned(name.to_vec()),
            title: Values::Owned(Vec::new()),
        }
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
    properties: UserInfoProperties,
    name: Values<u8>,
}

impl Default for EmptyList {
    fn default() -> Self {
        Self {
            properties: UserInfoProperties {
                unique_id: 0,
                status_bits: 0x4000,
            },
            name: Values::Owned(Vec::new()),
        }
    }
}

enum Binning<'a> {
    Edges(&'a [f64]),
    Regular((usize, f64, f64)),
}

impl Binning<'_> {
    fn count(&self) -> Option<usize> {
        match *self {
            Self::Edges(edges) if valid_edges(edges) => Some(edges.len() - 1),
            Self::Regular((n, min, max)) if valid_bounds(n, min, max) => Some(n),
            _ => None,
        }
    }

    fn axis(self, name: &[u8]) -> Result<Axis, Error> {
        match self {
            Self::Edges(edges) => Ok(Axis::new(name, edges.to_vec(), false)),
            Self::Regular((n, min, max)) => {
                let mut edges = vec![0.; n + 1];
                fill_uniform(&mut edges, min, max);
                if !valid_edges(&edges) {
                    return Err(Error::codec(
                        ErrorKind::InvalidRequest,
                        "unresolvable regular histogram bin edges",
                    ));
                }
                Ok(Axis::new(name, edges, true))
            }
        }
    }
}

// Each regular X row is contiguous, with flow cells on both sides.
// Inactive dimensions occupy a single row or plane without flow padding.
fn rows<const D: usize>(shape: [usize; D]) -> impl Iterator<Item = std::ops::Range<usize>> {
    let nx = shape[0];
    let ny = shape.get(1).copied().unwrap_or(1);
    let nz = shape.get(2).copied().unwrap_or(1);
    (0..nz).flat_map(move |z| {
        (0..ny).map(move |y| {
            let plane = if D == 3 { (z + 1) * (ny + 2) } else { 0 };
            let row = if D >= 2 { y + 1 } else { 0 };
            let start = (plane + row) * (nx + 2) + 1;
            start..start + nx
        })
    })
}

impl<T: Copy + Default> Histogram<T, 1> {
    /// Construct a histogram from increasing finite X edges and one content per regular bin.
    pub fn from_bins(edges: impl AsRef<[f64]>, contents: impl AsRef<[T]>) -> Result<Self, Error> {
        Self::build([Binning::Edges(edges.as_ref())], contents.as_ref())
    }

    /// Construct an evenly spaced histogram over a finite increasing range.
    pub fn from_regular_bins(min: f64, max: f64, contents: impl AsRef<[T]>) -> Result<Self, Error> {
        let contents = contents.as_ref();
        Self::build([Binning::Regular((contents.len(), min, max))], contents)
    }

    /// Set the underflow and overflow bin contents.
    pub fn with_flows(mut self, underflow: T, overflow: T) -> Self {
        let bins = self.bins.as_mut_slice();
        bins[0] = underflow;
        bins[bins.len() - 1] = overflow;
        self
    }

    /// Bin contents between the two flow bins.
    pub fn bins(&self) -> &[T] {
        let bins = self.with_flow_bins();
        &bins[1..bins.len() - 1]
    }

    /// X bin edges, including both endpoints.
    pub fn edges(&self) -> &[f64] {
        self.x_edges()
    }
}

impl<T: Copy + Default> Histogram<T, 2> {
    /// Construct from X and Y edges and regular contents in X-fastest order.
    ///
    /// ```
    /// let h = froot::TH2I::from_bins([0., 1., 3.], [-1., 0., 1.], [1, 2, 3, 4])?;
    /// assert_eq!(h.bin([0, 1]), Some(3));
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn from_bins(
        x: impl AsRef<[f64]>,
        y: impl AsRef<[f64]>,
        contents: impl AsRef<[T]>,
    ) -> Result<Self, Error> {
        Self::build(
            [Binning::Edges(x.as_ref()), Binning::Edges(y.as_ref())],
            contents.as_ref(),
        )
    }

    /// Construct from X and Y `(count, min, max)` ranges and X-fastest contents.
    pub fn from_regular_bins(
        x: (usize, f64, f64),
        y: (usize, f64, f64),
        contents: impl AsRef<[T]>,
    ) -> Result<Self, Error> {
        Self::build([x, y].map(Binning::Regular), contents.as_ref())
    }

    /// Iterate regular bins in X-fastest order, skipping all flow cells.
    pub fn bins(&self) -> impl Iterator<Item = T> + '_ {
        self.regular_bins()
    }

    /// Y bin edges, including both endpoints.
    pub fn y_edges(&self) -> &[f64] {
        self.header.axes[1].edges.as_slice()
    }
}

impl<T: Copy + Default> Histogram<T, 3> {
    /// Construct from X, Y and Z edges. X varies fastest, then Y, then Z.
    pub fn from_bins(
        x: impl AsRef<[f64]>,
        y: impl AsRef<[f64]>,
        z: impl AsRef<[f64]>,
        contents: impl AsRef<[T]>,
    ) -> Result<Self, Error> {
        Self::build(
            [
                Binning::Edges(x.as_ref()),
                Binning::Edges(y.as_ref()),
                Binning::Edges(z.as_ref()),
            ],
            contents.as_ref(),
        )
    }

    /// Construct from three `(count, min, max)` ranges and X-fastest contents.
    pub fn from_regular_bins(
        x: (usize, f64, f64),
        y: (usize, f64, f64),
        z: (usize, f64, f64),
        contents: impl AsRef<[T]>,
    ) -> Result<Self, Error> {
        Self::build([x, y, z].map(Binning::Regular), contents.as_ref())
    }

    /// Iterate regular bins in X-fastest order, skipping all flow cells.
    pub fn bins(&self) -> impl Iterator<Item = T> + '_ {
        self.regular_bins()
    }

    /// Y bin edges, including both endpoints.
    pub fn y_edges(&self) -> &[f64] {
        self.header.axes[1].edges.as_slice()
    }

    /// Z bin edges, including both endpoints.
    pub fn z_edges(&self) -> &[f64] {
        self.header.axes[2].edges.as_slice()
    }
}

impl<T: Copy + Default, const D: usize> Histogram<T, D> {
    fn build(input: [Binning<'_>; D], contents: &[T]) -> Result<Self, Error> {
        let invalid = || {
            Error::codec(
                ErrorKind::InvalidRequest,
                "invalid histogram edges or bin count",
            )
        };
        let mut shape = [0; D];
        for (n, axis) in shape.iter_mut().zip(&input) {
            *n = axis.count().ok_or_else(invalid)?;
        }
        let cells = shape
            .iter()
            .try_fold(1usize, |cells, n| cells.checked_mul(n + 2))
            .filter(|&cells| cells <= i32::MAX as usize)
            .ok_or_else(invalid)?;
        if shape.iter().product::<usize>() != contents.len() {
            return Err(invalid());
        }
        let mut input = input.into_iter();
        let mut axis = |name: &[u8]| {
            input
                .next()
                .unwrap_or(Binning::Regular((1, 0., 1.)))
                .axis(name)
        };
        let axes = [axis(b"xaxis")?, axis(b"yaxis")?, axis(b"zaxis")?];
        let mut bins = vec![T::default(); cells];
        for (row, values) in rows(shape).zip(contents.chunks_exact(shape[0])) {
            bins[row].copy_from_slice(values);
        }
        let dimension = match D {
            1 => Dimension::One,
            2 => Dimension::Two([1., 0., 0., 0.]),
            3 => Dimension::Three([0.; 7]),
            _ => unreachable!("histogram dimension"),
        };
        Ok(Self {
            bins: Values::Owned(bins),
            header: Header {
                named: Name::new(b""),
                axes,
                dimension,
                sumw2: Values::Owned(Vec::new()),
                contour: Values::Owned(Vec::new()),
                style: Style::default(),
                statistics: [0., 0., 0., 0., 0., -1111., -1111., 0.],
                options: Values::Owned(Vec::new()),
                functions: EmptyList::default(),
                error_option: 0,
                stat_overflows: 2,
            },
        })
    }

    /// Number of regular bins along each axis, in X, Y, Z order.
    pub fn shape(&self) -> [usize; D] {
        std::array::from_fn(|i| self.header.axes[i].bins)
    }

    /// Read a regular bin by zero-based coordinates. Out-of-range coordinates return `None`.
    pub fn bin(&self, mut indices: [usize; D]) -> Option<T> {
        for (index, n) in indices.iter_mut().zip(self.shape()) {
            if *index >= n {
                return None;
            }
            *index += 1;
        }
        self.bin_with_flow(indices)
    }

    /// Read a bin by ROOT bin numbers. Each axis runs from 0 (underflow)
    /// through 1..=N (regular bins) to N + 1 (overflow).
    pub fn bin_with_flow(&self, indices: [usize; D]) -> Option<T> {
        let mut offset = 0;
        for (index, n) in indices.into_iter().zip(self.shape()).rev() {
            if index >= n + 2 {
                return None;
            }
            offset = offset * (n + 2) + index;
        }
        Some(self.with_flow_bins()[offset])
    }

    fn regular_bins(&self) -> impl Iterator<Item = T> + '_ {
        rows(self.shape()).flat_map(|row| self.with_flow_bins()[row].iter().copied())
    }

    /// Set the histogram payload's name and title.
    pub fn with_name_title(mut self, name: impl AsRef<[u8]>, title: impl AsRef<[u8]>) -> Self {
        self.header.named.name = Values::Owned(name.as_ref().to_vec());
        self.header.named.title = Values::Owned(title.as_ref().to_vec());
        self
    }

    /// Set the X axis title.
    pub fn with_x_title(mut self, title: impl AsRef<[u8]>) -> Self {
        self.header.axes[0].named.title = Values::Owned(title.as_ref().to_vec());
        self
    }

    /// Set the Y axis title.
    pub fn with_y_title(mut self, title: impl AsRef<[u8]>) -> Self {
        self.header.axes[1].named.title = Values::Owned(title.as_ref().to_vec());
        self
    }

    /// Set the Z axis title.
    pub fn with_z_title(mut self, title: impl AsRef<[u8]>) -> Self {
        self.header.axes[2].named.title = Values::Owned(title.as_ref().to_vec());
        self
    }

    /// Attach one nonnegative squared error per bin, including all flow cells.
    pub fn with_sumw2(mut self, values: impl AsRef<[f64]>) -> Result<Self, Error> {
        let values = values.as_ref();
        if values.len() != self.bins.as_slice().len()
            || values.iter().any(|value| !value.is_finite() || *value < 0.)
        {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "invalid histogram per-bin squared errors",
            ));
        }
        self.header.sumw2 = Values::Owned(values.to_vec());
        Ok(self)
    }

    pub fn name(&self) -> &[u8] {
        self.header.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.header.named.title.as_slice()
    }
    pub fn x_title(&self) -> &[u8] {
        self.header.axes[0].named.title.as_slice()
    }
    pub fn y_title(&self) -> &[u8] {
        self.header.axes[1].named.title.as_slice()
    }
    pub fn z_title(&self) -> &[u8] {
        self.header.axes[2].named.title.as_slice()
    }

    /// X bin edges, including both endpoints.
    pub fn x_edges(&self) -> &[f64] {
        self.header.axes[0].edges.as_slice()
    }

    /// True when all active axes use ROOT's uniform binning representation.
    pub fn has_uniform_bins(&self) -> bool {
        self.header.axes[..D].iter().all(|axis| axis.uniform)
    }

    pub fn entries(&self) -> f64 {
        self.header.statistics[0]
    }

    /// All cells in ROOT order, with underflow and overflow on each axis.
    pub fn with_flow_bins(&self) -> &[T] {
        self.bins.as_slice()
    }

    /// Stored squared errors in ROOT bin order. A histogram without an
    /// explicit `fSumw2` array has no stored per-bin squared errors.
    pub fn sumw2(&self) -> Option<&[f64]> {
        let values = self.header.sumw2.as_slice();
        (!values.is_empty()).then_some(values)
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
