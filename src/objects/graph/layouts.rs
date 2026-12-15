//! Matched graph base, point counter and error-array declarations.
use super::{TGraph, TGraphAsymmErrors, TGraphErrors};
use crate::objects::{
    declaration::{Class, Element},
    histogram::layouts::Layouts,
    plots,
};
use crate::{PrimitiveType, SourceCatalog};

const fn series(version: u32, name: &'static [u8], title: &'static [u8]) -> Element {
    plots::pointer(name, title, b"double*", 48, version, b"fNpoints", b"TGraph")
}

pub(super) static GRAPH: Class = Class::new(
    b"TGraph",
    5,
    0xb932984f,
    &[
        plots::NAMED,
        Element::base(b"TAttLine", b"Line attributes", 2, 0x94074549, 16),
        Element::base(b"TAttFill", b"Fill area attributes", 2, 0xffd92a92, 16),
        Element::base(b"TAttMarker", b"Marker attributes", 3, 0x291d8bec, 16),
        plots::count(b"fNpoints", b"Number of points <= fMaxSize"),
        series(5, b"fX", b"[fNpoints] array of X points"),
        series(5, b"fY", b"[fNpoints] array of Y points"),
        Element::internal_object_pointer(
            b"fFunctions",
            b"Pointer to list of functions (fits and user)",
            b"TList*",
        ),
        Element::internal_object_pointer(
            b"fHistogram",
            b"Pointer to histogram used for drawing axis",
            b"TH1F*",
        ),
        Element::scalar(
            b"fMinimum",
            b"Minimum value for plotting along y",
            PrimitiveType::F64,
        ),
        Element::scalar(
            b"fMaximum",
            b"Maximum value for plotting along y",
            PrimitiveType::F64,
        ),
        Element::internal_string(b"fOption", b"Options used for drawing the graph"),
    ],
);

// TGraph v4 ends after fMaximum. Both derived classes stayed at v3
// when fOption was added to TGraph, changing all three checksums.
static GRAPH4: Class = Class::new(b"TGraph", 4, 0x05f7f465, GRAPH.elements.split_at(11).0);

const fn symmetric(base: &Class) -> [Element; 3] {
    [
        plots::base(base, b"Graph graphics class", 192),
        series(base.version, b"fEX", b"[fNpoints] array of X errors"),
        series(base.version, b"fEY", b"[fNpoints] array of Y errors"),
    ]
}
const fn asymmetric(base: &Class) -> [Element; 5] {
    [
        plots::base(base, b"Graph graphics class", 192),
        series(base.version, b"fEXlow", b"[fNpoints] array of X low errors"),
        series(
            base.version,
            b"fEXhigh",
            b"[fNpoints] array of X high errors",
        ),
        series(base.version, b"fEYlow", b"[fNpoints] array of Y low errors"),
        series(
            base.version,
            b"fEYhigh",
            b"[fNpoints] array of Y high errors",
        ),
    ]
}

pub(super) trait Specification {
    const CLASS_INFO: &'static Class;
    const LEGACY: &'static Class;
}
impl Specification for TGraph {
    const CLASS_INFO: &'static Class = &GRAPH;
    const LEGACY: &'static Class = &GRAPH4;
}
impl Specification for TGraphErrors {
    const CLASS_INFO: &'static Class =
        &Class::new(b"TGraphErrors", 3, 0xbdadb119, &const { symmetric(&GRAPH) });
    const LEGACY: &'static Class = &Class::new(
        b"TGraphErrors",
        3,
        0x2a7ce30f,
        &const { symmetric(&GRAPH4) },
    );
}
impl Specification for TGraphAsymmErrors {
    const CLASS_INFO: &'static Class = &Class::new(
        b"TGraphAsymmErrors",
        3,
        0x206d5315,
        &const { asymmetric(&GRAPH) },
    );
    const LEGACY: &'static Class = &Class::new(
        b"TGraphAsymmErrors",
        3,
        0xcc46af3b,
        &const { asymmetric(&GRAPH4) },
    );
}

pub(super) struct Layout {
    markers: [Option<u16>; 2],
    pub axes: Option<Layouts>,
}

impl Layout {
    pub fn qualify<G: Specification>(catalog: &SourceCatalog) -> Option<Self> {
        let markers = [(&GRAPH4, G::LEGACY), (&GRAPH, G::CLASS_INFO)].map(|(base, class)| {
            if class.name != base.name {
                plots::matches(catalog, class)?;
            }
            plots::matches(catalog, base)?
                .members()
                .find(|m| m.name == b"TAttMarker")?
                .base_version
        });
        if markers == [None, None] {
            return None;
        }
        Some(Self {
            markers,
            axes: Layouts::qualify::<f32, 1>(catalog),
        })
    }
    pub fn marker(&self, version: u16) -> Option<u16> {
        match version {
            4 => self.markers[0],
            5 => self.markers[1],
            _ => None,
        }
    }
}
