use crate::PrimitiveType::{Bool, F32, F64, I16, I32, U16};
use crate::SourceCatalog;
use crate::objects::declaration::{Class, Element};
use crate::objects::plots::{NAMED, base, count, pointer, qualified};

use super::{Dimension, Histogram};

// Each concrete ROOT class has two bases. Its dimension selects the
// histogram base and its native bin type selects the TArray base.
pub(in crate::objects) trait Specification {
    const DECLARATION: &'static Class;
    const TH1_V7_CHECKSUM: Option<u32> = None;
}

pub(in crate::objects) trait Storage: Copy + Default {
    const ARRAY: &'static Class;
    const BASE: Element;

    fn from_bytes(bytes: &[u8]) -> Self;
    fn slice(values: &[Self]) -> crate::PrimitiveSlice<'_>;
}

macro_rules! storage {
    ($ty:ty, $kind:ident, $array:literal, $checksum:literal, $title:literal,
     $description:literal, $pointer:literal, $code:literal) => {
        impl Storage for $ty {
            const ARRAY: &'static Class = &Class::new(
                $array,
                1,
                $checksum,
                &[
                    Element::base(b"TArray", b"Abstract array base class", 1, 0x7021b2, 16),
                    pointer(
                        b"fArray",
                        $description,
                        $pointer,
                        $code,
                        1,
                        b"fN",
                        b"TArray",
                    ),
                ],
            );
            const BASE: Element = Element::base($array, $title, 1, $checksum, 24);

            fn from_bytes(bytes: &[u8]) -> Self {
                Self::from_be_bytes(bytes.try_into().expect("native bin width"))
            }

            fn slice(values: &[Self]) -> crate::PrimitiveSlice<'_> {
                crate::PrimitiveSlice::$kind(values)
            }
        }
    };
}

// Dictionary evidence from the ROOT 6.40.04 histogram fixture.
storage!(
    i8,
    I8,
    b"TArrayC",
    0xae879936,
    b"Array of chars",
    b"[fN] Array of fN chars",
    b"char*",
    41
);
storage!(
    i16,
    I16,
    b"TArrayS",
    0x035c9314,
    b"Array of shorts",
    b"[fN] Array of fN shorts",
    b"short*",
    42
);
storage!(
    i32,
    I32,
    b"TArrayI",
    0xd9d571c7,
    b"Array of ints",
    b"[fN] Array of fN 32 bit integers",
    b"int*",
    43
);
storage!(
    i64,
    I64,
    b"TArrayL64",
    0x18e70794,
    b"Array of long64s",
    b"[fN] Array of fN long64s",
    b"Long64_t*",
    56
);
storage!(
    f32,
    F32,
    b"TArrayF",
    0x5a0bf6f1,
    b"Array of floats",
    b"[fN] Array of fN floats",
    b"float*",
    45
);
storage!(
    f64,
    F64,
    b"TArrayD",
    0x7139ef34,
    b"Array of doubles",
    b"[fN] Array of fN doubles",
    b"double*",
    48
);

const BASE_1: Element = base(&TH1, b"1-Dim histogram base class", 976);
const BASE_2: Element = base(&TH2, b"2-Dim histogram base class", 1008);
const BASE_3: Element = base(&TH3, b"3-Dim histogram base class", 1040);

macro_rules! histogram {
    ($name:ident, $ty:ty, $dim:literal, $base:ident, $version:literal, $checksum:literal $(, $old:literal)?) => {
        #[doc = concat!("ROOT ", stringify!($dim), "D [histogram](Histogram) with native `", stringify!($ty), "` bins.")]
        pub type $name = Histogram<$ty, $dim>;

        impl Specification for $name {
            const DECLARATION: &'static Class = &Class::new(
                stringify!($name).as_bytes(), $version, $checksum,
                &[$base, <$ty as Storage>::BASE],
            );
            $(const TH1_V7_CHECKSUM: Option<u32> = Some($old);)?
        }
    };
}

// The optional final checksum identifies the storage class over TH1 v7.
// See tests/fixtures/histogram for the producer matrix. L only has v0.
histogram!(TH1C, i8, 1, BASE_1, 3, 0x36f6e4ad, 0x2d7e0eec);
histogram!(TH1S, i16, 1, BASE_1, 3, 0x8c4d9dcb, 0x82d4c80a);
histogram!(TH1I, i32, 1, BASE_1, 3, 0x627564f6, 0x58fc8f35);
histogram!(TH1L, i64, 1, BASE_1, 0, 0xe7618979);
histogram!(TH1F, f32, 1, BASE_1, 3, 0xe2939644, 0xd91ac083);
histogram!(TH1D, f64, 1, BASE_1, 3, 0xf9b1569f, 0xf03880de);
histogram!(TH2C, i8, 2, BASE_2, 4, 0xbd0010fe, 0x0715e683);
histogram!(TH2S, i16, 2, BASE_2, 4, 0x1256ca1c, 0x5c6c9fa1);
histogram!(TH2I, i32, 2, BASE_2, 4, 0xe87e9147, 0x329466cc);
histogram!(TH2L, i64, 2, BASE_2, 0, 0x9db41852);
histogram!(TH2F, f32, 2, BASE_2, 4, 0x689cc295, 0xb2b2981a);
histogram!(TH2D, f64, 2, BASE_2, 4, 0x7fba82f0, 0xc9d05875);
histogram!(TH3C, i8, 3, BASE_3, 4, 0xa1ff8d94, 0xa2300749);
histogram!(TH3S, i16, 3, BASE_3, 4, 0xf75646b2, 0xf786c067);
histogram!(TH3I, i32, 3, BASE_3, 4, 0xcd7e0ddd, 0xcdae8792);
histogram!(TH3L, i64, 3, BASE_3, 0, 0xaaaf7998);
histogram!(TH3F, f32, 3, BASE_3, 4, 0x4d9c3f2b, 0x4dccb8e0);
histogram!(TH3D, f64, 3, BASE_3, 4, 0x64b9ff86, 0x64ea793b);

static TH1: Class = Class::new(
    b"TH1",
    8,
    0x1c3740c4,
    &[
        NAMED,
        Element::base(b"TAttLine", b"Line attributes", 2, 0x94074549, 16),
        Element::base(b"TAttFill", b"Fill area attributes", 2, 0xffd92a92, 16),
        Element::base(b"TAttMarker", b"Marker attributes", 3, 0x291d8bec, 16),
        Element::scalar(
            b"fNcells",
            b"Number of bins(1D), cells (2D) +U/Overflows",
            I32,
        ),
        Element::object(b"fXaxis", b"X axis descriptor", b"TAxis", 216),
        Element::object(b"fYaxis", b"Y axis descriptor", b"TAxis", 216),
        Element::object(b"fZaxis", b"Z axis descriptor", b"TAxis", 216),
        Element::scalar(b"fBarOffset", b"(1000*offset) for bar charts or legos", I16),
        Element::scalar(b"fBarWidth", b"(1000*width) for bar charts or legos", I16),
        Element::scalar(b"fEntries", b"Number of entries", F64),
        Element::scalar(b"fTsumw", b"Total Sum of weights", F64),
        Element::scalar(b"fTsumw2", b"Total Sum of squares of weights", F64),
        Element::scalar(b"fTsumwx", b"Total Sum of weight*X", F64),
        Element::scalar(b"fTsumwx2", b"Total Sum of weight*X*X", F64),
        Element::scalar(b"fMaximum", b"Maximum value for plotting", F64),
        Element::scalar(b"fMinimum", b"Minimum value for plotting", F64),
        Element::scalar(b"fNormFactor", b"Normalization factor", F64),
        array(b"fContour", b"Array to display contour levels"),
        array(b"fSumw2", b"Array of sum of squares of weights"),
        Element::internal_string(b"fOption", b"Histogram options"),
        Element::member(
            b"TStreamerObjectPointer",
            b"fFunctions",
            b"->Pointer to list of functions (fits and user)",
            b"TList*",
            63,
            8,
        ),
        count(b"fBufferSize", b"fBuffer size"),
        pointer(
            b"fBuffer",
            b"[fBufferSize] entry buffer",
            b"double*",
            48,
            8,
            b"fBufferSize",
            b"TH1",
        ),
        enumeration(
            b"fBinStatErrOpt",
            b"Option for bin statistical errors",
            b"TH1::EBinErrorOpt",
        ),
        enumeration(
            b"fStatOverflows",
            b"Per object flag to use under/overflows in statistics",
            b"TH1::EStatOverflows",
        ),
    ],
);

const SUM_Y: Element = Element::scalar(b"fTsumwy", b"Total Sum of weight*Y", F64);
const SUM_Y2: Element = Element::scalar(b"fTsumwy2", b"Total Sum of weight*Y*Y", F64);
const SUM_XY: Element = Element::scalar(b"fTsumwxy", b"Total Sum of weight*X*Y", F64);

static TH2: Class = Class::new(b"TH2", 5, 0x0182347f, &th2_fields(BASE_1));

const fn th2_fields(th1: Element) -> [Element; 5] {
    [
        th1,
        Element::scalar(b"fScalefactor", b"Scale factor", F64),
        SUM_Y,
        SUM_Y2,
        SUM_XY,
    ]
}

static TH3: Class = Class::new(b"TH3", 6, 0x42d2445f, &th3_fields(BASE_1));

const fn th3_fields(th1: Element) -> [Element; 9] {
    [
        th1,
        Element::base(b"TAtt3D", b"3D attributes", 1, 0x757a, 8),
        SUM_Y,
        SUM_Y2,
        SUM_XY,
        Element::scalar(b"fTsumwz", b"Total Sum of weight*Z", F64),
        Element::scalar(b"fTsumwz2", b"Total Sum of weight*Z*Z", F64),
        Element::scalar(b"fTsumwxz", b"Total Sum of weight*X*Z", F64),
        Element::scalar(b"fTsumwyz", b"Total Sum of weight*Y*Z", F64),
    ]
}

static T_ATT_3D: Class = Class::new(b"TAtt3D", 1, 0x757a, &[]);

static T_AXIS: Class = Class::new(
    b"TAxis",
    10,
    0x5a496e70,
    &[
        NAMED,
        Element::base(b"TAttAxis", b"Axis attributes", 4, 0x5c6fff3e, 48),
        Element::scalar(b"fNbins", b"Number of bins", I32),
        Element::scalar(b"fXmin", b"Low edge of first bin", F64),
        Element::scalar(b"fXmax", b"Upper edge of last bin", F64),
        array(b"fXbins", b"Bin edges array in X"),
        Element::scalar(b"fFirst", b"First bin to display", I32),
        Element::scalar(b"fLast", b"Last bin to display", I32),
        Element::scalar(b"fBits2", b"Second bit status word", U16),
        Element::scalar(
            b"fTimeDisplay",
            b"On/off displaying time values instead of numerics",
            Bool,
        ),
        Element::internal_string(b"fTimeFormat", b"Date&time format, ex: 09/12/99 12:34:00"),
        Element::internal_object_pointer(b"fLabels", b"List of labels", b"THashList*"),
        Element::internal_object_pointer(b"fModLabs", b"List of modified labels", b"TList*"),
    ],
);

static T_ATT_AXIS: Class = Class::new(
    b"TAttAxis",
    4,
    0x5c6fff3e,
    &[
        Element::scalar(
            b"fNdivisions",
            b"Number of divisions(10000*n3 + 100*n2 + n1)",
            I32,
        ),
        Element::scalar(b"fAxisColor", b"Color of the line axis", I16),
        Element::scalar(b"fLabelColor", b"Color of labels", I16),
        Element::scalar(b"fLabelFont", b"Font for labels", I16),
        Element::scalar(b"fLabelOffset", b"Offset of labels", F32),
        Element::scalar(b"fLabelSize", b"Size of labels", F32),
        Element::scalar(b"fTickLength", b"Length of tick marks", F32),
        Element::scalar(b"fTitleOffset", b"Offset of axis title", F32),
        Element::scalar(b"fTitleSize", b"Size of axis title", F32),
        Element::scalar(b"fTitleColor", b"Color of axis title", I16),
        Element::scalar(b"fTitleFont", b"Font for axis title", I16),
    ],
);

static T_ARRAY: Class = Class::new(
    b"TArray",
    1,
    0x7021b2,
    &[count(b"fN", b"Number of array elements")],
);

pub(super) fn declarations(
    class: &'static Class,
    array: &'static Class,
    dimension: &Dimension,
    visit: &mut dyn FnMut(&'static Class) -> Result<(), crate::Error>,
) -> Result<(), crate::Error> {
    visit(class)?;
    match dimension {
        Dimension::Two(_) => visit(&TH2)?,
        Dimension::Three(_) => {
            visit(&TH3)?;
            visit(&T_ATT_3D)?;
        }
        Dimension::One => {}
    }
    // Axis edges, contours and squared errors always use TArrayD.
    if array.name != f64::ARRAY.name {
        visit(array)?;
    }
    [&TH1, &T_AXIS, &T_ATT_AXIS, f64::ARRAY, &T_ARRAY]
        .into_iter()
        .try_for_each(visit)
}

// The same concrete class version can have two different chains of base
// classes. These are the versions and checksums in the stored StreamerInfo,
// independent of the file header (a file can contain several versions).
#[derive(Clone, Copy)]
pub(super) struct Base {
    pub th1: u16,
    pub wrapper: Option<u16>,
    pub marker: u16,
}

#[derive(Clone, Copy)]
pub(super) struct Axis {
    pub modified_labels: bool,
}

pub(in crate::objects) struct Layouts {
    pub(super) bare: Option<(u16, Base)>,
    histograms: [(u16, Option<Base>); 4],
    axes: [(u16, Option<Axis>); 2],
}

/// The historical layout ends before the indicated field. A new suffix in
/// the current dictionary must never change the members of an older one.
fn predecessor(
    current: &Class,
    version: u16,
    checksum: u32,
    first_missing: &[u8],
) -> Option<Class> {
    let end = current
        .elements
        .iter()
        .position(|field| field.name == first_missing)?;
    Some(Class::new(
        current.name,
        version,
        checksum,
        &current.elements[..end],
    ))
}

impl Layouts {
    pub(in crate::objects) fn qualify<T: Storage, const D: usize>(
        catalog: &SourceCatalog,
    ) -> Option<Self>
    where
        Histogram<T, D>: Specification,
    {
        let class = Histogram::<T, D>::DECLARATION;
        if let Some(bare) = Self::geant4(catalog, class) {
            return Some(bare);
        }
        let old_checksum = Histogram::<T, D>::TH1_V7_CHECKSUM;
        let base7 = predecessor(&TH1, 7, 0x3f5eb8a3, b"fStatOverflows")?;
        let axis9 = predecessor(&T_AXIS, 9, 0xd9b23b36, b"fModLabs")?;

        let matches = |class: &Class| crate::objects::plots::matches(catalog, class);
        if D == 3 {
            matches(&T_ATT_3D)?;
        }

        // ROOT 6.12 and 6.16 use identical outer versions and the same
        // TH2 v4 / TH3 v5, but the TH1 v7 -> v8 change affects every
        // checksum in the chain. Qualify each complete chain together.
        let resolve = |version: u16, checksum: Option<u32>, th1: &Class| {
            let checksum = checksum?;
            let marker = matches(th1)?
                .members()
                .find(|m| m.name == b"TAttMarker")?
                .base_version?;
            let first = base(th1, b"", 0);
            let current = u32::from(version) == class.version;
            let (parent, wrapper) = match D {
                1 => (first, None),
                2 => {
                    let v = if current { 5 } else { 4 };
                    let hash = if th1.version == 7 {
                        0x8b2d4de4
                    } else {
                        TH2.checksum
                    };
                    qualified(catalog, TH2.name, v, hash, &th2_fields(first))?;
                    (Element::base(TH2.name, b"", v, hash, 0), Some(v))
                }
                3 => {
                    let v = if current { 6 } else { 5 };
                    let hash = if th1.version == 7 {
                        0xc91f73f4
                    } else {
                        TH3.checksum
                    };
                    qualified(catalog, TH3.name, v, hash, &th3_fields(first))?;
                    (Element::base(TH3.name, b"", v, hash, 0), Some(v))
                }
                _ => return None,
            };
            qualified(catalog, class.name, version, checksum, &[parent, T::BASE])?;
            Some(Base {
                th1: th1.version as u16,
                wrapper,
                marker,
            })
        };
        let previous = if D == 1 { 2 } else { 3 };
        let histograms = [
            (1, old_checksum.filter(|_| D == 1), &base7),
            (previous, old_checksum, &base7),
            (previous, old_checksum.map(|_| class.checksum), &TH1),
            (class.version as u16, Some(class.checksum), &TH1),
        ]
        .map(|(version, checksum, th1)| (version, resolve(version, checksum, th1)));
        let axes = [
            (
                9,
                matches(&axis9).map(|_| Axis {
                    modified_labels: false,
                }),
            ),
            (
                10,
                matches(&T_AXIS).map(|_| Axis {
                    modified_labels: true,
                }),
            ),
        ];
        (histograms.iter().any(|(_, base)| base.is_some())
            && axes.iter().any(|(_, axis)| axis.is_some()))
        .then_some(Self {
            bare: None,
            histograms,
            axes,
        })
    }

    pub(super) fn polygon(catalog: &SourceCatalog) -> Option<Self> {
        crate::objects::plots::matches(catalog, &TH2)?;
        crate::objects::plots::matches(catalog, &TH1)?;
        crate::objects::plots::matches(catalog, &T_AXIS)?;
        Some(Self {
            bare: None,
            histograms: [(0, None); 4],
            axes: [
                (
                    10,
                    Some(Axis {
                        modified_labels: true,
                    }),
                ),
                (0, None),
            ],
        })
    }

    // The Geant4 writer uses bare version headers for the histogram and
    // its bases, counted frames for the attributes and axes, and a v4 list.
    // Require its dictionary chain before selecting the uncounted transport.
    fn geant4(catalog: &SourceCatalog, class: &Class) -> Option<Self> {
        let (version, checksum, wrapper) = match class.name {
            b"TH1D" => (1, 0x0b288969, None),
            b"TH1F" => (1, 0x0b2a56bd, None),
            b"TH2D" => (3, 0x0b2b45ef, Some(3)),
            b"TH2F" => (3, 0x0b2d1343, Some(3)),
            b"TH3D" => (3, 0x0b2e0275, Some(4)),
            b"TH3F" => (3, 0x0b2fcfc9, Some(4)),
            _ => return None,
        };
        let require = |name: &[u8], version, checksum| {
            let source = catalog.resolve(name, Some(version)).ok()?;
            (source.checksum() == Some(checksum)).then_some(source)
        };
        let concrete = require(class.name, version, checksum)?;
        if !concrete
            .members()
            .map(|m| m.name)
            .eq(class.elements.iter().map(|m| m.name))
        {
            return None;
        }
        if let Some(v) = wrapper {
            require(
                class.elements[0].name,
                v,
                if v == 3 { 0xbf2601d9 } else { 0x67cc93e2 },
            )?;
        }
        require(b"TH1", 3, 0x5668b3d7)?;
        require(b"TAxis", 6, 0x011dfab4)?;
        require(b"TAttAxis", 4, 0x532a3b8c)?;
        require(b"TAttLine", 1, 0x51a23e92)?;
        require(b"TAttFill", 1, 0x47c56358)?;
        require(b"TAttMarker", 1, 0xfacd2184)?;
        Some(Self {
            bare: Some((
                version,
                Base {
                    th1: 3,
                    wrapper,
                    marker: 1,
                },
            )),
            histograms: [(0, None); 4],
            axes: [
                (
                    6,
                    Some(Axis {
                        modified_labels: false,
                    }),
                ),
                (0, None),
            ],
        })
    }

    pub(super) fn base(&self, version: u16) -> Option<Base> {
        self.histograms
            .iter()
            .find_map(|&(v, base)| base.filter(|_| v == version))
    }

    pub(super) fn axis(&self, version: u16) -> Option<Axis> {
        self.axes
            .iter()
            .find_map(|&(v, axis)| axis.filter(|_| v == version))
    }
}

pub(super) const fn array(name: &'static [u8], title: &'static [u8]) -> Element {
    Element::member(b"TStreamerObjectAny", name, title, b"TArrayD", 62, 24)
}

const fn enumeration(
    name: &'static [u8],
    title: &'static [u8],
    type_name: &'static [u8],
) -> Element {
    Element::member(b"TStreamerBasicType", name, title, type_name, 3, 4)
}
