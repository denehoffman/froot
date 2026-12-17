//! A profile's histogram holds weighted sums. Public bin contents are means.
mod payload;

use super::{Axis, Binning, Dimension, Histogram, Values, axis_labels, rows};
use crate::{Error, ErrorKind};
pub(in crate::objects) use payload::View;

/// ROOT profile with one, two or three independent coordinates.
/// Use [TProfile], [TProfile2D] or [TProfile3D] to select the dimension.
pub struct Profile<const D: usize> {
    histogram: Histogram<f64, D>,
    data: Data,
}

/// Mean Y per X bin.
pub type TProfile = Profile<1>;
/// Mean Z per X,Y bin.
pub type TProfile2D = Profile<2>;
/// Mean T per X,Y,Z bin.
pub type TProfile3D = Profile<3>;

/// Stored ROOT profile error option. The default is the error on the mean.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum ProfileError {
    #[default]
    Mean = 0,
    /// Standard deviation (ROOT option s).
    Spread = 1,
    /// Mean error with a uniform unit-width fallback at zero spread (i).
    Integer = 2,
    /// Inverse square root of the sum of weights (g).
    Gaussian = 3,
}

/// Statistics of a single profile cell. Empty bins have zero mean and error.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfileBin {
    pub mean: f64,
    pub error: f64,
    /// Sum of event weights, as returned by ROOT's GetBinEntries.
    pub entries: f64,
    pub effective_entries: f64,
}

struct Data {
    weights: Values<f64>,
    weight_squares: Values<f64>,
    error: ProfileError,
    limits: [f64; 2],
    moments: [f64; 2],
}

macro_rules! profile {
    ($ty:ident, $($axis:ident),+) => {
        impl $ty {
            /// Start an empty profile with explicit bin edges on each axis.
            pub fn new($($axis: impl AsRef<[f64]>),+) -> Result<Self, Error> {
                Self::build([$(Binning::Edges($axis.as_ref())),+])
            }

            /// Start with uniform axes specified as (bin count, minimum, maximum).
            pub fn from_regular_bins($($axis: (usize, f64, f64)),+) -> Result<Self, Error> {
                Self::build([$(Binning::Regular($axis)),+])
            }

            /// Add a measurement with unit weight. Returns false for a value
            /// outside the profile's stored measurement limits.
            pub fn fill(&mut self, $($axis: f64,)+ value: f64) -> Result<bool, Error> {
                self.add([$($axis),+], value, 1.)
            }

            /// Add a weighted measurement, including underflow and overflow cells.
            pub fn fill_weighted(&mut self, $($axis: f64,)+ value: f64, weight: f64) -> Result<bool, Error> {
                self.add([$($axis),+], value, weight)
            }
        }
    };
}
profile!(TProfile, x);
profile!(TProfile2D, x, y);
profile!(TProfile3D, x, y, z);

impl TProfile {
    pub fn edges(&self) -> &[f64] {
        self.x_edges()
    }
}

impl<const D: usize> Profile<D> {
    fn build(axes: [Binning<'_>; D]) -> Result<Self, Error> {
        // At least three double arrays must fit in a counted ROOT frame.
        let cells = axes
            .iter()
            .try_fold(1usize, |n, axis| n.checked_mul(axis.count()? + 2));
        if cells.is_none_or(|n| n > 0x3fff_ffff / (3 * size_of::<f64>())) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "invalid profile axes or cell extent",
            ));
        }
        let mut histogram = Histogram::allocate(axes, None)?;
        let cells = histogram.with_flow_bins().len();
        histogram.header.sumw2 = Values::Owned(vec![0.; cells]);
        Ok(Self {
            histogram,
            data: Data {
                weights: Values::Owned(vec![0.; cells]),
                weight_squares: Values::Owned(Vec::new()),
                error: ProfileError::Mean,
                limits: [0.; 2],
                moments: [0.; 2],
            },
        })
    }

    fn axes(&self) -> &[Axis; 3] {
        self.histogram.axes()
    }
    fn axes_mut(&mut self) -> &mut [Axis; 3] {
        self.histogram.axes_mut()
    }
    axis_labels!(0, x_label, x_labels, with_x_labels);
    axis_labels!(1, y_label, y_labels, with_y_labels);
    axis_labels!(2, z_label, z_labels, with_z_labels);

    pub fn name(&self) -> &[u8] {
        self.histogram.name()
    }
    pub fn title(&self) -> &[u8] {
        self.histogram.title()
    }
    pub fn with_name_title(mut self, name: impl AsRef<[u8]>, title: impl AsRef<[u8]>) -> Self {
        self.histogram = self.histogram.with_name_title(name, title);
        self
    }

    pub fn x_title(&self) -> &[u8] {
        self.histogram.x_title()
    }
    pub fn y_title(&self) -> &[u8] {
        self.histogram.y_title()
    }
    pub fn z_title(&self) -> &[u8] {
        self.histogram.z_title()
    }
    pub fn with_x_title(mut self, title: impl AsRef<[u8]>) -> Self {
        self.histogram = self.histogram.with_x_title(title);
        self
    }
    pub fn with_y_title(mut self, title: impl AsRef<[u8]>) -> Self {
        self.histogram = self.histogram.with_y_title(title);
        self
    }
    pub fn with_z_title(mut self, title: impl AsRef<[u8]>) -> Self {
        self.histogram = self.histogram.with_z_title(title);
        self
    }
    pub fn x_edges(&self) -> &[f64] {
        self.histogram.x_edges()
    }
    pub fn y_edges(&self) -> &[f64] {
        self.axes()[1].edges.as_slice()
    }
    pub fn z_edges(&self) -> &[f64] {
        self.axes()[2].edges.as_slice()
    }
    pub fn has_uniform_bins(&self) -> bool {
        self.histogram.has_uniform_bins()
    }
    pub fn shape(&self) -> [usize; D] {
        self.histogram.shape()
    }
    pub fn entries(&self) -> f64 {
        self.histogram.entries()
    }
    pub fn error_mode(&self) -> ProfileError {
        self.data.error
    }
    pub fn with_error_mode(mut self, mode: ProfileError) -> Self {
        self.data.error = mode;
        self
    }
    /// Limits on the measured value, if the producer set them.
    pub fn value_limits(&self) -> Option<[f64; 2]> {
        let [min, max] = self.data.limits;
        (min != max).then_some([min, max])
    }

    /// Weighted mean at zero-based regular bin coordinates.
    pub fn bin(&self, indices: [usize; D]) -> Option<f64> {
        self.bin_stats(indices).map(|cell| cell.mean)
    }
    /// Weighted mean by ROOT bin numbers, including flow cells.
    pub fn bin_with_flow(&self, indices: [usize; D]) -> Option<f64> {
        self.bin_stats_with_flow(indices).map(|cell| cell.mean)
    }
    pub fn bin_stats(&self, indices: [usize; D]) -> Option<ProfileBin> {
        Some(self.cell(self.histogram.offset(indices, false)?))
    }
    pub fn bin_stats_with_flow(&self, indices: [usize; D]) -> Option<ProfileBin> {
        Some(self.cell(self.histogram.offset(indices, true)?))
    }
    /// Iterate the regular means in X-fastest order.
    pub fn bins(&self) -> impl Iterator<Item = f64> + '_ {
        rows(self.shape()).flatten().map(|i| self.cell(i).mean)
    }
    /// Iterate all means including flow cells in ROOT storage order.
    pub fn with_flow_bins(&self) -> impl ExactSizeIterator<Item = f64> + '_ {
        (0..self.data.weights.as_slice().len()).map(|i| self.cell(i).mean)
    }

    fn cell(&self, i: usize) -> ProfileBin {
        let entries = self.data.weights.as_slice()[i];
        let effective_entries = match self.data.weight_squares.as_slice().get(i) {
            Some(&w2) if w2 > 0. => entries * entries / w2,
            Some(_) => 0.,
            None => entries,
        };
        if entries == 0. {
            return ProfileBin {
                entries,
                effective_entries,
                mean: 0.,
                error: 0.,
            };
        }
        let mean = self.histogram.with_flow_bins()[i] / entries;
        let square = self.histogram.header.sumw2.as_slice()[i] / entries;
        let spread = (square - mean * mean).abs().sqrt();
        let error = match self.data.error {
            ProfileError::Spread => spread,
            ProfileError::Gaussian => 1. / entries.sqrt(),
            ProfileError::Integer if spread == 0. => 1. / (12. * effective_entries).sqrt(),
            ProfileError::Mean | ProfileError::Integer => spread / effective_entries.sqrt(),
        };
        ProfileBin {
            mean,
            error,
            entries,
            effective_entries,
        }
    }

    fn add(&mut self, coordinates: [f64; D], value: f64, weight: f64) -> Result<bool, Error> {
        if !value.is_finite() || !weight.is_finite() || coordinates.iter().any(|x| !x.is_finite()) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "non-finite profile fill",
            ));
        }
        if self
            .value_limits()
            .is_some_and(|[min, max]| value < min || value > max)
        {
            return Ok(false);
        }
        let mut flow = false;
        let indices = std::array::from_fn(|axis| {
            let edges = self.axes()[axis].edges.as_slice();
            let i = edges.partition_point(|&edge| edge <= coordinates[axis]);
            flow |= i == 0 || i == edges.len();
            i
        });
        let i = self
            .histogram
            .offset(indices, true)
            .expect("validated profile axes");
        let data = &mut self.data;
        if weight != 1. && data.weight_squares.as_slice().is_empty() {
            // All previous fills had unit weight.
            data.weight_squares = Values::Owned(data.weights.as_slice().to_vec());
        }
        if let Some(sum) = data.weight_squares.as_mut_slice().get_mut(i) {
            *sum += weight * weight;
        }
        data.weights.as_mut_slice()[i] += weight;
        self.histogram.bins.as_mut_slice()[i] += weight * value;
        let header = &mut self.histogram.header;
        header.sumw2.as_mut_slice()[i] += weight * value * value;
        header.statistics[0] += 1.;
        // kNeutral uses ROOT's default policy of excluding flows from moments.
        if flow && header.stat_overflows != 1 {
            return Ok(true);
        }
        let x = coordinates[0];
        header.statistics[1] += weight;
        header.statistics[2] += weight * weight;
        header.statistics[3] += weight * x;
        header.statistics[4] += weight * x * x;
        let add_y = |s: &mut [f64]| {
            let y = coordinates[1];
            s[0] += weight * y;
            s[1] += weight * y * y;
            s[2] += weight * x * y;
        };
        match &mut header.dimension {
            Dimension::One => {}
            Dimension::Two(s) => add_y(&mut s[1..]),
            Dimension::Three(s) => {
                add_y(s);
                let z = coordinates[2];
                s[3] += weight * z;
                s[4] += weight * z * z;
                s[5] += weight * x * z;
                s[6] += weight * coordinates[1] * z;
            }
        }
        data.moments[0] += weight * value;
        data.moments[1] += weight * value * value;
        Ok(true)
    }
}
