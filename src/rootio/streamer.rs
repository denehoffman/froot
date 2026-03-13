use std::sync::OnceLock;

use crate::rootio::classes::common::{TNamedV1, TObjArrayV3};
use crate::rootio::write::{WriteBuffer, WriteContext, wrap_object_any_new_class};
use crate::rootio::{RootObjectCodec, encode_framed_object};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct StreamerDesc {
    pub(crate) class_name: &'static str,
    pub(crate) version: i16,
}

pub(crate) fn tree_writer_streamer_info_payload() -> &'static [u8] {
    static PAYLOAD: OnceLock<Vec<u8>> = OnceLock::new();
    PAYLOAD
        .get_or_init(build_tree_writer_streamer_info_payload)
        .as_slice()
}

fn build_tree_writer_streamer_info_payload() -> Vec<u8> {
    let objects = TREE_WRITER_STREAMERS
        .iter()
        .map(|info| {
            wrap_object_any_new_class(
                "TStreamerInfo",
                &encode_framed_object(&TStreamerInfoV9 { info }),
            )
        })
        .collect();

    encode_framed_object(&TListV5 {
        name: "TList",
        objects,
    })
}

#[derive(Clone, Copy, Debug)]
enum StreamerElementKind {
    Base {
        base_version: i32,
    },
    BasicType,
    BasicPointer {
        count_name: &'static str,
        count_class: &'static str,
        count_version: i32,
    },
    Object,
    ObjectAny,
    ObjectPointer,
    String,
    Stl {
        stl_type: i32,
        c_type: i32,
    },
}

#[derive(Clone, Copy, Debug)]
struct CountLeafDef {
    name: &'static str,
    class_name: &'static str,
    version: i32,
}

#[derive(Clone, Copy, Debug)]
struct StreamerElementDef {
    kind: StreamerElementKind,
    name: &'static str,
    title: &'static str,
    type_code: i32,
    type_name: &'static str,
    size: i32,
    array_length: i32,
    array_dim: i32,
    max_index: [i32; 5],
}

impl StreamerElementDef {
    const fn base(
        name: &'static str,
        title: &'static str,
        type_code: i32,
        size: i32,
        base_version: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::Base { base_version },
            name,
            title,
            type_code,
            type_name: "BASE",
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn basic(
        name: &'static str,
        title: &'static str,
        type_code: i32,
        type_name: &'static str,
        size: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::BasicType,
            name,
            title,
            type_code,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn basic_pointer(
        name: &'static str,
        title: &'static str,
        type_code: i32,
        type_name: &'static str,
        size: i32,
        count_leaf: CountLeafDef,
    ) -> Self {
        Self {
            kind: StreamerElementKind::BasicPointer {
                count_name: count_leaf.name,
                count_class: count_leaf.class_name,
                count_version: count_leaf.version,
            },
            name,
            title,
            type_code,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn object(
        name: &'static str,
        title: &'static str,
        type_code: i32,
        type_name: &'static str,
        size: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::Object,
            name,
            title,
            type_code,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn object_any(
        name: &'static str,
        title: &'static str,
        type_name: &'static str,
        size: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::ObjectAny,
            name,
            title,
            type_code: 62,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn object_pointer(
        name: &'static str,
        title: &'static str,
        type_name: &'static str,
        size: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::ObjectPointer,
            name,
            title,
            type_code: 64,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn string(name: &'static str, title: &'static str) -> Self {
        Self {
            kind: StreamerElementKind::String,
            name,
            title,
            type_code: 65,
            type_name: "TString",
            size: 24,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }

    const fn stl(
        name: &'static str,
        title: &'static str,
        type_name: &'static str,
        size: i32,
        stl_type: i32,
        c_type: i32,
    ) -> Self {
        Self {
            kind: StreamerElementKind::Stl { stl_type, c_type },
            name,
            title,
            type_code: 300,
            type_name,
            size,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct StreamerInfoDef {
    class_name: &'static str,
    class_version: i32,
    checksum: u32,
    elements: &'static [StreamerElementDef],
}

struct TListV5 {
    name: &'static str,
    objects: Vec<Vec<u8>>,
}

impl RootObjectCodec for TListV5 {
    const CLASS_NAME: &'static str = "TList";
    const VERSION: i16 = 5;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.write_u16(1);
        buffer.write_u32(0);
        buffer.write_u32(0);
        buffer.write_tstring(self.name.as_bytes());
        buffer.write_i32(i32::try_from(self.objects.len()).unwrap_or(i32::MAX));
        for object in &self.objects {
            buffer.extend_from_slice(object);
            buffer.push_u8(0);
        }
    }
}

struct TStreamerInfoV9<'a> {
    info: &'a StreamerInfoDef,
}

impl RootObjectCodec for TStreamerInfoV9<'_> {
    const CLASS_NAME: &'static str = "TStreamerInfo";
    const VERSION: i16 = 9;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TNamedV1::new(
            self.info.class_name,
            "",
        )));
        buffer.write_u32(self.info.checksum);
        buffer.write_i32(self.info.class_version);

        let elements = self
            .info
            .elements
            .iter()
            .map(encode_streamer_element)
            .collect();
        let array = encode_framed_object(&TObjArrayV3::new(elements));
        buffer.extend_from_slice(&wrap_object_any_new_class("TObjArray", &array));
    }
}

struct TStreamerElementV4<'a> {
    element: &'a StreamerElementDef,
}

impl RootObjectCodec for TStreamerElementV4<'_> {
    const CLASS_NAME: &'static str = "TStreamerElement";
    const VERSION: i16 = 4;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TNamedV1::new(
            self.element.name,
            self.element.title,
        )));
        buffer.write_i32(self.element.type_code);
        buffer.write_i32(self.element.size);
        buffer.write_i32(self.element.array_length);
        buffer.write_i32(self.element.array_dim);
        for index in self.element.max_index {
            buffer.write_i32(index);
        }
        buffer.write_tstring(self.element.type_name.as_bytes());
    }
}

struct TStreamerBaseV3<'a> {
    element: &'a StreamerElementDef,
    base_version: i32,
}

impl RootObjectCodec for TStreamerBaseV3<'_> {
    const CLASS_NAME: &'static str = "TStreamerBase";
    const VERSION: i16 = 3;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
        buffer.write_i32(self.base_version);
    }
}

struct TStreamerBasicTypeV2<'a> {
    element: &'a StreamerElementDef,
}

impl RootObjectCodec for TStreamerBasicTypeV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerBasicType";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
    }
}

struct TStreamerBasicPointerV2<'a> {
    element: &'a StreamerElementDef,
    count_name: &'static str,
    count_class: &'static str,
    count_version: i32,
}

impl RootObjectCodec for TStreamerBasicPointerV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerBasicPointer";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
        buffer.write_i32(self.count_version);
        buffer.write_tstring(self.count_name.as_bytes());
        buffer.write_tstring(self.count_class.as_bytes());
    }
}

struct TStreamerObjectV2<'a> {
    element: &'a StreamerElementDef,
}

impl RootObjectCodec for TStreamerObjectV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerObject";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
    }
}

struct TStreamerObjectAnyV2<'a> {
    element: &'a StreamerElementDef,
}

impl RootObjectCodec for TStreamerObjectAnyV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerObjectAny";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
    }
}

struct TStreamerObjectPointerV2<'a> {
    element: &'a StreamerElementDef,
}

impl RootObjectCodec for TStreamerObjectPointerV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerObjectPointer";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
    }
}

struct TStreamerStringV2<'a> {
    element: &'a StreamerElementDef,
}

impl RootObjectCodec for TStreamerStringV2<'_> {
    const CLASS_NAME: &'static str = "TStreamerString";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
    }
}

struct TStreamerStlV3<'a> {
    element: &'a StreamerElementDef,
    stl_type: i32,
    c_type: i32,
}

impl RootObjectCodec for TStreamerStlV3<'_> {
    const CLASS_NAME: &'static str = "TStreamerSTL";
    const VERSION: i16 = 3;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.extend_from_slice(&encode_framed_object(&TStreamerElementV4 {
            element: self.element,
        }));
        buffer.write_i32(self.stl_type);
        buffer.write_i32(self.c_type);
    }
}

fn encode_streamer_element(element: &StreamerElementDef) -> Vec<u8> {
    match element.kind {
        StreamerElementKind::Base { base_version } => wrap_object_any_new_class(
            "TStreamerBase",
            &encode_framed_object(&TStreamerBaseV3 {
                element,
                base_version,
            }),
        ),
        StreamerElementKind::BasicType => wrap_object_any_new_class(
            "TStreamerBasicType",
            &encode_framed_object(&TStreamerBasicTypeV2 { element }),
        ),
        StreamerElementKind::BasicPointer {
            count_name,
            count_class,
            count_version,
        } => wrap_object_any_new_class(
            "TStreamerBasicPointer",
            &encode_framed_object(&TStreamerBasicPointerV2 {
                element,
                count_name,
                count_class,
                count_version,
            }),
        ),
        StreamerElementKind::Object => wrap_object_any_new_class(
            "TStreamerObject",
            &encode_framed_object(&TStreamerObjectV2 { element }),
        ),
        StreamerElementKind::ObjectAny => wrap_object_any_new_class(
            "TStreamerObjectAny",
            &encode_framed_object(&TStreamerObjectAnyV2 { element }),
        ),
        StreamerElementKind::ObjectPointer => wrap_object_any_new_class(
            "TStreamerObjectPointer",
            &encode_framed_object(&TStreamerObjectPointerV2 { element }),
        ),
        StreamerElementKind::String => wrap_object_any_new_class(
            "TStreamerString",
            &encode_framed_object(&TStreamerStringV2 { element }),
        ),
        StreamerElementKind::Stl { stl_type, c_type } => wrap_object_any_new_class(
            "TStreamerSTL",
            &encode_framed_object(&TStreamerStlV3 {
                element,
                stl_type,
                c_type,
            }),
        ),
    }
}

const TTREE_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TNamed",
        "The basis for a named object (name, title)",
        67,
        64,
        1,
    ),
    StreamerElementDef::base("TAttLine", "Line attributes", 0, 16, 2),
    StreamerElementDef::base("TAttFill", "Fill area attributes", 0, 16, 2),
    StreamerElementDef::base("TAttMarker", "Marker attributes", 0, 16, 3),
    StreamerElementDef::basic("fEntries", "Number of entries", 16, "Long64_t", 8),
    StreamerElementDef::basic(
        "fTotBytes",
        "Total number of bytes in all branches before compression",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fZipBytes",
        "Total number of bytes in all branches after compression",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fSavedBytes",
        "Number of autosaved bytes",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fFlushedBytes",
        "Number of auto-flushed bytes",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fWeight",
        "Tree weight (see TTree::SetWeight)",
        8,
        "double",
        8,
    ),
    StreamerElementDef::basic(
        "fTimerInterval",
        "Timer interval in milliseconds",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fScanField",
        "Number of runs before prompting in Scan",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic("fUpdate", "Update frequency for EntryLoop", 3, "int", 4),
    StreamerElementDef::basic(
        "fDefaultEntryOffsetLen",
        "Initial Length of fEntryOffset table in the basket buffers",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fNClusterRange",
        "Number of Cluster range in addition to the one defined by 'AutoFlush'",
        6,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fMaxEntries",
        "Maximum number of entries in case of circular buffers",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fMaxEntryLoop",
        "Maximum number of entries to process",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fMaxVirtualSize",
        "Maximum total size of buffers kept in memory",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fAutoSave",
        "Autosave tree when fAutoSave entries written or -fAutoSave (compressed) bytes produced",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fAutoFlush",
        "Auto-flush tree when fAutoFlush entries written or -fAutoFlush (compressed) bytes produced",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fEstimate",
        "Number of entries to estimate histogram limits",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic_pointer(
        "fClusterRangeEnd",
        "[fNClusterRange] Last entry of a cluster range.",
        56,
        "Long64_t*",
        8,
        CountLeafDef {
            name: "fNClusterRange",
            class_name: "TTree",
            version: 20,
        },
    ),
    StreamerElementDef::basic_pointer(
        "fClusterSize",
        "[fNClusterRange] Number of entries in each cluster for a given range.",
        56,
        "Long64_t*",
        8,
        CountLeafDef {
            name: "fNClusterRange",
            class_name: "TTree",
            version: 20,
        },
    ),
    StreamerElementDef::object_any(
        "fIOFeatures",
        "IO features to define for newly-written baskets and branches.",
        "ROOT::TIOFeatures",
        1,
    ),
    StreamerElementDef::object("fBranches", "List of Branches", 61, "TObjArray", 64),
    StreamerElementDef::object(
        "fLeaves",
        "Direct pointers to individual branch leaves",
        61,
        "TObjArray",
        64,
    ),
    StreamerElementDef::object_pointer(
        "fAliases",
        "List of aliases for expressions based on the tree branches.",
        "TList*",
        8,
    ),
    StreamerElementDef::object_any("fIndexValues", "Sorted index values", "TArrayD", 24),
    StreamerElementDef::object_any("fIndex", "Index of sorted values", "TArrayI", 24),
    StreamerElementDef::object_pointer(
        "fTreeIndex",
        "Pointer to the tree Index (if any)",
        "TVirtualIndex*",
        8,
    ),
    StreamerElementDef::object_pointer(
        "fFriends",
        "pointer to list of friend elements",
        "TList*",
        8,
    ),
    StreamerElementDef::object_pointer(
        "fUserInfo",
        "pointer to a list of user objects associated to this Tree",
        "TList*",
        8,
    ),
    StreamerElementDef::object_pointer(
        "fBranchRef",
        "Branch supporting the TRefTable (if any)",
        "TBranchRef*",
        8,
    ),
];

const TNAMED_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base("TObject", "Basic ROOT object", 66, 16, 1),
    StreamerElementDef::string("fName", "object identifier"),
    StreamerElementDef::string("fTitle", "object title"),
];

const TOBJECT_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::basic(
        "fUniqueID",
        "object unique identifier",
        13,
        "unsigned int",
        4,
    ),
    StreamerElementDef::basic("fBits", "bit field status word", 15, "unsigned int", 4),
];

const TATTLINE_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::basic("fLineColor", "Line color", 2, "short", 2),
    StreamerElementDef::basic("fLineStyle", "Line style", 2, "short", 2),
    StreamerElementDef::basic("fLineWidth", "Line width", 2, "short", 2),
];

const TATTFILL_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::basic("fFillColor", "Fill area color", 2, "short", 2),
    StreamerElementDef::basic("fFillStyle", "Fill area style", 2, "short", 2),
];

const TATTMARKER_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::basic("fMarkerColor", "Marker color", 2, "short", 2),
    StreamerElementDef::basic("fMarkerStyle", "Marker style", 2, "short", 2),
    StreamerElementDef::basic("fMarkerSize", "Marker size", 5, "float", 4),
];

const TIOFEATURES_ELEMENTS: &[StreamerElementDef] = &[StreamerElementDef::basic(
    "fIOBits",
    "",
    11,
    "unsigned char",
    1,
)];

const TBRANCH_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TNamed",
        "The basis for a named object (name, title)",
        67,
        64,
        1,
    ),
    StreamerElementDef::base("TAttFill", "Fill area attributes", 0, 16, 2),
    StreamerElementDef::basic("fCompress", "Compression level and algorithm", 3, "int", 4),
    StreamerElementDef::basic("fBasketSize", "Initial Size of  Basket Buffer", 3, "int", 4),
    StreamerElementDef::basic(
        "fEntryOffsetLen",
        "Initial Length of fEntryOffset table in the basket buffers",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic("fWriteBasket", "Last basket number written", 3, "int", 4),
    StreamerElementDef::basic(
        "fEntryNumber",
        "Current entry number (last one filled in this branch)",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::object_any(
        "fIOFeatures",
        "IO features for newly-created baskets.",
        "ROOT::TIOFeatures",
        1,
    ),
    StreamerElementDef::basic("fOffset", "Offset of this branch", 3, "int", 4),
    StreamerElementDef::basic(
        "fMaxBaskets",
        "Maximum number of Baskets so far",
        6,
        "int",
        4,
    ),
    StreamerElementDef::basic("fSplitLevel", "Branch split level", 3, "int", 4),
    StreamerElementDef::basic("fEntries", "Number of entries", 16, "Long64_t", 8),
    StreamerElementDef::basic(
        "fFirstEntry",
        "Number of the first entry in this branch",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fTotBytes",
        "Total number of bytes in all leaves before compression",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fZipBytes",
        "Total number of bytes in all leaves after compression",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::object(
        "fBranches",
        "-> List of Branches of this branch",
        61,
        "TObjArray",
        64,
    ),
    StreamerElementDef::object(
        "fLeaves",
        "-> List of leaves of this branch",
        61,
        "TObjArray",
        64,
    ),
    StreamerElementDef::object(
        "fBaskets",
        "-> List of baskets of this branch",
        61,
        "TObjArray",
        64,
    ),
    StreamerElementDef::basic_pointer(
        "fBasketBytes",
        "[fMaxBaskets] Length of baskets on file",
        43,
        "int*",
        8,
        CountLeafDef {
            name: "fMaxBaskets",
            class_name: "TBranch",
            version: 13,
        },
    ),
    StreamerElementDef::basic_pointer(
        "fBasketEntry",
        "[fMaxBaskets] Table of first entry in each basket",
        56,
        "Long64_t*",
        8,
        CountLeafDef {
            name: "fMaxBaskets",
            class_name: "TBranch",
            version: 13,
        },
    ),
    StreamerElementDef::basic_pointer(
        "fBasketSeek",
        "[fMaxBaskets] Addresses of baskets on file",
        56,
        "Long64_t*",
        8,
        CountLeafDef {
            name: "fMaxBaskets",
            class_name: "TBranch",
            version: 13,
        },
    ),
    StreamerElementDef::string(
        "fFileName",
        "Name of file where buffers are stored (\"\" if in same file as Tree header)",
    ),
];

const TLEAF_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TNamed",
        "The basis for a named object (name, title)",
        67,
        64,
        1,
    ),
    StreamerElementDef::basic(
        "fLen",
        "Number of fixed length elements in the leaf's data.",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fLenType",
        "Number of bytes for this data type",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fOffset",
        "Offset in ClonesArray object (if one)",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fIsRange",
        "(=true if leaf has a range, false otherwise).  This is equivalent to being a 'leafcount'.  For a TLeafElement the range information is actually store in the TBranchElement.",
        18,
        "bool",
        1,
    ),
    StreamerElementDef::basic(
        "fIsUnsigned",
        "(=true if unsigned, false otherwise)",
        18,
        "bool",
        1,
    ),
    StreamerElementDef::object_pointer(
        "fLeafCount",
        "Pointer to Leaf count if variable length (we do not own the counter)",
        "TLeaf*",
        8,
    ),
];

const TLEAF_B_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        1,
        "char",
        1,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        1,
        "char",
        1,
    ),
];

const TLEAF_S_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        2,
        "short",
        2,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        2,
        "short",
        2,
    ),
];

const TLEAF_I_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        3,
        "int",
        4,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        3,
        "int",
        4,
    ),
];

const TLEAF_L_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        16,
        "Long64_t",
        8,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        16,
        "Long64_t",
        8,
    ),
];

const TLEAF_O_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        18,
        "bool",
        1,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        18,
        "bool",
        1,
    ),
];

const TLEAF_F_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        5,
        "float",
        4,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        5,
        "float",
        4,
    ),
];

const TLEAF_D_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base(
        "TLeaf",
        "Leaf: description of a Branch data type",
        0,
        112,
        2,
    ),
    StreamerElementDef::basic(
        "fMinimum",
        "Minimum value if leaf range is specified",
        8,
        "double",
        8,
    ),
    StreamerElementDef::basic(
        "fMaximum",
        "Minimum value if leaf range is specified",
        8,
        "double",
        8,
    ),
];

const TLIST_ELEMENTS: &[StreamerElementDef] = &[StreamerElementDef::base(
    "TSeqCollection",
    "Sequenceable collection ABC",
    0,
    48,
    0,
)];

const TSEQ_COLLECTION_ELEMENTS: &[StreamerElementDef] = &[StreamerElementDef::base(
    "TCollection",
    "Collection abstract base class",
    0,
    48,
    3,
)];

const TCOLLECTION_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base("TObject", "Basic ROOT object", 66, 16, 1),
    StreamerElementDef::string("fName", "name of the collection"),
    StreamerElementDef::basic("fSize", "number of elements in collection", 3, "int", 4),
];

const TBRANCH_REF_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base("TBranch", "Branch descriptor", 0, 600, 13),
    StreamerElementDef::object_pointer("fRefTable", "pointer to the TRefTable", "TRefTable*", 8),
];

const TREF_TABLE_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base("TObject", "Basic ROOT object", 66, 16, 1),
    StreamerElementDef::basic("fSize", "dummy for backward compatibility", 3, "int", 4),
    StreamerElementDef::object_pointer(
        "fParents",
        "array of Parent objects  (eg TTree branch) holding the referenced objects",
        "TObjArray*",
        8,
    ),
    StreamerElementDef::object_pointer("fOwner", "Object owning this TRefTable", "TObject*", 8),
    StreamerElementDef::stl(
        "fProcessGUIDs",
        "UUIDs of TProcessIDs used in fParentIDs",
        "vector<string>",
        24,
        1,
        61,
    ),
];

const TOBJ_ARRAY_ELEMENTS: &[StreamerElementDef] = &[
    StreamerElementDef::base("TSeqCollection", "Sequenceable collection ABC", 0, 48, 0),
    StreamerElementDef::basic("fLowerBound", "Lower bound of the array", 3, "int", 4),
    StreamerElementDef::basic(
        "fLast",
        "Last element in array containing an object",
        3,
        "int",
        4,
    ),
];

const TREE_WRITER_STREAMERS: &[StreamerInfoDef] = &[
    StreamerInfoDef {
        class_name: "TTree",
        class_version: 20,
        checksum: 1_919_213_695,
        elements: TTREE_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TNamed",
        class_version: 1,
        checksum: 3_753_331_260,
        elements: TNAMED_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TObject",
        class_version: 1,
        checksum: 2_417_737_773,
        elements: TOBJECT_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TAttLine",
        class_version: 2,
        checksum: 2_483_504_457,
        elements: TATTLINE_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TAttFill",
        class_version: 2,
        checksum: 4_292_422_290,
        elements: TATTFILL_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TAttMarker",
        class_version: 3,
        checksum: 689_802_220,
        elements: TATTMARKER_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "ROOT::TIOFeatures",
        class_version: 7,
        checksum: 446_770_960,
        elements: TIOFEATURES_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TBranch",
        class_version: 13,
        checksum: 278_366_892,
        elements: TBRANCH_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafB",
        class_version: 1,
        checksum: 253_643_614,
        elements: TLEAF_B_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafS",
        class_version: 1,
        checksum: 353_169_103,
        elements: TLEAF_S_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafI",
        class_version: 1,
        checksum: 2_120_920_601,
        elements: TLEAF_I_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafL",
        class_version: 1,
        checksum: 3_727_820_898,
        elements: TLEAF_L_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafO",
        class_version: 1,
        checksum: 44_976_339,
        elements: TLEAF_O_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafF",
        class_version: 1,
        checksum: 987_602_290,
        elements: TLEAF_F_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeafD",
        class_version: 1,
        checksum: 294_553_462,
        elements: TLEAF_D_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TLeaf",
        class_version: 2,
        checksum: 1_830_715_730,
        elements: TLEAF_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TList",
        class_version: 5,
        checksum: 1_774_568_379,
        elements: TLIST_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TSeqCollection",
        class_version: 0,
        checksum: 4_234_951_622,
        elements: TSEQ_COLLECTION_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TCollection",
        class_version: 3,
        checksum: 1_474_546_588,
        elements: TCOLLECTION_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TString",
        class_version: 2,
        checksum: 95_257,
        elements: &[],
    },
    StreamerInfoDef {
        class_name: "TBranchRef",
        class_version: 1,
        checksum: 593_540_093,
        elements: TBRANCH_REF_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TRefTable",
        class_version: 3,
        checksum: 2_357_812_101,
        elements: TREF_TABLE_ELEMENTS,
    },
    StreamerInfoDef {
        class_name: "TObjArray",
        class_version: 3,
        checksum: 2_845_730_130,
        elements: TOBJ_ARRAY_ELEMENTS,
    },
];
