use super::metadata::{Class, Element};
use crate::vector::{CLASS_VERSION, VectorProfile};

const fn vector_classes() -> [Class; 11] {
    let mut classes = [const { Class::new(b"", 0, 0, &[]) }; 11];
    let mut index = 0;
    while index < classes.len() {
        let profile = VectorProfile::ALL[index];
        classes[index] = Class::new(profile.name, CLASS_VERSION, profile.checksum, &[]);
        index += 1;
    }
    classes
}

// ROOT uses the compiled collection dictionary for primitive vectors. A
// primitive vector key or branch does not persist a class StreamerInfo for it.
static TARGETS: [Class; 11] = vector_classes();

pub(super) static LORENTZ: Class = Class::new(
    crate::vector::LORENTZ_NAME,
    CLASS_VERSION,
    crate::vector::LORENTZ_CHECKSUM,
    &[],
);

pub(super) fn declaration(profile: VectorProfile) -> &'static Class {
    &TARGETS[profile.kind as usize]
}

// These are the TBranchElement 10 and TLeafElement 1 definitions recorded
// by the pinned producer when it uses ordinary primitive vector branches.
const BRANCH: &[Element] = &[
    Element::base(b"TBranch", b"Branch descriptor", 13, 278366892, 600),
    Element::internal_string(b"fClassName", b"Class name of referenced object"),
    Element::internal_string(b"fParentName", b"Name of parent class"),
    Element::internal_string(
        b"fClonesName",
        b"Name of class in TClonesArray or (STL) collection (if any)",
    ),
    Element::scalar(
        b"fCheckSum",
        b"CheckSum of class",
        crate::PrimitiveType::U32,
    ),
    Element::scalar(
        b"fClassVersion",
        b"Version number of class",
        crate::PrimitiveType::I16,
    ),
    Element::scalar(
        b"fID",
        b"element serial number in fInfo",
        crate::PrimitiveType::I32,
    ),
    Element::scalar(b"fType", b"Branch type", crate::PrimitiveType::I32),
    Element::scalar(
        b"fStreamerType",
        b"branch streamer type",
        crate::PrimitiveType::I32,
    ),
    Element::scalar(
        b"fMaximum",
        b"Maximum entries for a TClonesArray or variable array",
        crate::PrimitiveType::I32,
    ),
    Element::internal_object_pointer(
        b"fBranchCount",
        b"pointer to primary branchcount branch",
        b"TBranchElement*",
    ),
    Element::internal_object_pointer(
        b"fBranchCount2",
        b"pointer to secondary branchcount branch",
        b"TBranchElement*",
    ),
];

const LEAF: &[Element] = &[
    Element::base(
        b"TLeaf",
        b"Leaf: description of a Branch data type",
        2,
        1830715730,
        112,
    ),
    Element::scalar(
        b"fID",
        b"element serial number in fInfo",
        crate::PrimitiveType::I32,
    ),
    Element::scalar(b"fType", b"leaf type", crate::PrimitiveType::I32),
];

pub(super) const CLASSES: &[Class] = &[
    Class::new(b"TBranchElement", 10, 3880738403, BRANCH),
    Class::new(b"TLeafElement", 1, 2689566867, LEAF),
];
