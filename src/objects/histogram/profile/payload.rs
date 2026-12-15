//! TProfile wraps a dense double histogram and adds per-cell weights,
//! error policy, measurement range and two additional moments.
use super::{Data, Profile, ProfileError};
use crate::objects::{
    BoundObject, NamedObject, codec,
    declaration::{Class, Element},
    histogram::{
        Histogram, TH1D, TH2D, TH3D,
        layouts::{Layouts, Specification, array},
        payload::{self, read_array, write_array},
    },
    plots,
};
use crate::wire::Encoder;
use crate::{
    Directory, EncoderRegistry, Error, KeyDescriptor, MemoryBudget, PrimitiveType, io::ByteSource,
};
use std::io::{self, Seek, Write};

macro_rules! declare {
    ($dim:literal, $name:literal, $version:literal, $checksum:literal,
     $parent:ident, $size:literal, $value:literal, $lower:literal, $entries:literal) => {
        impl Specification for Profile<$dim> {
            const DECLARATION: &'static Class = &Class::new(
                $name,
                $version,
                $checksum,
                &[
                    plots::base(
                        $parent::DECLARATION,
                        concat!($dim, "-Dim histograms (one double per channel)").as_bytes(),
                        $size,
                    ),
                    array(b"fBinEntries", $entries),
                    Element::member(
                        b"TStreamerBasicType",
                        b"fErrorMode",
                        b"Option to compute errors",
                        b"EErrorType",
                        3,
                        4,
                    ),
                    Element::scalar(
                        concat!("f", $value, "min").as_bytes(),
                        concat!("Lower limit in ", $value, " (if set)").as_bytes(),
                        PrimitiveType::F64,
                    ),
                    Element::scalar(
                        concat!("f", $value, "max").as_bytes(),
                        concat!("Upper limit in ", $value, " (if set)").as_bytes(),
                        PrimitiveType::F64,
                    ),
                    Element::scalar(
                        concat!("fTsumw", $lower).as_bytes(),
                        concat!("Total Sum of weight*", $value).as_bytes(),
                        PrimitiveType::F64,
                    ),
                    Element::scalar(
                        concat!("fTsumw", $lower, "2").as_bytes(),
                        concat!("Total Sum of weight*", $value, "*", $value).as_bytes(),
                        PrimitiveType::F64,
                    ),
                    array(b"fBinSumw2", b"Array of sum of squares of weights per bin"),
                ],
            );
        }
    };
}
declare!(
    1,
    b"TProfile",
    7,
    0x4bedee54,
    TH1D,
    1000,
    "Y",
    "y",
    b"number of entries per bin"
);
declare!(
    2,
    b"TProfile2D",
    8,
    0x36a142ac,
    TH2D,
    1032,
    "Z",
    "z",
    b"Number of entries per bin"
);
declare!(
    3,
    b"TProfile3D",
    8,
    0xf60c6814,
    TH3D,
    1064,
    "T",
    "t",
    b"Number of entries per bin"
);

impl<const D: usize> NamedObject for Profile<D>
where
    Self: Specification,
    Histogram<f64, D>: Specification,
{
}

impl<const D: usize> codec::Codec for Profile<D>
where
    Self: Specification,
    Histogram<f64, D>: Specification,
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
            |catalog| {
                plots::matches(catalog, Self::DECLARATION)?;
                Layouts::qualify::<f64, D>(catalog)
            },
            |wire, budget, layout, pointers| {
                let mut body = wire.frame(Self::DECLARATION.version as u16)?;
                let base = Histogram::<f64, D>::DECLARATION.version as u16;
                body.clone().frame(base)?;
                let histogram = Histogram::<f64, D>::parse(&mut body, budget, layout, pointers)?;
                let n = histogram.with_flow_bins().len();
                let weights = read_array(&mut body, budget)?;
                if weights.as_slice().len() != n || histogram.sumw2().is_none() {
                    return Err(body.bad("inconsistent profile entry or moment array"));
                }
                let error = match body.u32()? {
                    0 => ProfileError::Mean,
                    1 => ProfileError::Spread,
                    2 => ProfileError::Integer,
                    3 => ProfileError::Gaussian,
                    _ => return Err(body.unsupported("unknown profile error mode")),
                };
                let limits = plots::doubles(&mut body)?;
                let moments = plots::doubles(&mut body)?;
                let weight_squares = read_array(&mut body, budget)?;
                if !weight_squares.as_slice().is_empty() && weight_squares.as_slice().len() != n {
                    return Err(body.bad("inconsistent profile weight square array"));
                }
                body.finish()?;
                Ok(Self {
                    histogram,
                    data: Data {
                        weights,
                        weight_squares,
                        error,
                        limits,
                        moments,
                    },
                })
            },
        )
    }

    fn bind<'a>(&'a self, _: &MemoryBudget, _: &EncoderRegistry) -> Result<BoundObject<'a>, Error> {
        Ok(BoundObject::bind_profile(View {
            class: Self::DECLARATION,
            histogram: self.histogram.view(),
            data: &self.data,
        }))
    }
}

pub(in crate::objects) struct View<'a> {
    pub class: &'static Class,
    histogram: payload::View<'a>,
    data: &'a Data,
}

impl View<'_> {
    pub fn visit_declarations(
        &self,
        visit: &mut dyn FnMut(&'static Class) -> Result<(), Error>,
    ) -> Result<(), Error> {
        visit(self.class)?;
        self.histogram.visit_declarations(visit)
    }

    pub fn emit<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let frame = e.begin_frame(self.class.version as u16)?;
        self.histogram.emit(e)?;
        write_array(e, self.data.weights.as_slice())?;
        e.u32(self.data.error as u32)?;
        for value in self.data.limits.into_iter().chain(self.data.moments) {
            e.u64(value.to_bits())?;
        }
        write_array(e, self.data.weight_squares.as_slice())?;
        e.end_frame(frame)
    }
}
