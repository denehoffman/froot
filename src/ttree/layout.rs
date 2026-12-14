//! Class-version evidence for TTree and TBranch. Feature frames are
//! independent, even when a legacy branch appears in a newer tree.
use super::*;

pub(super) const TREE: Versions = Versions {
    legacy: 19,
    with_features: 20,
};
pub(super) const BRANCH: Versions = Versions {
    legacy: 12,
    with_features: 13,
};

pub(super) struct Versions {
    legacy: u16,
    with_features: u16,
}

impl Versions {
    pub(super) fn has_features(&self, version: u16, wire: &Wire<'_>) -> Result<bool, Error> {
        if version == self.with_features {
            Ok(true)
        } else if version == self.legacy {
            Ok(false)
        } else {
            Err(wire.unsupported("ROOT metadata class version"))
        }
    }

    fn version(&self, io: Option<u16>) -> u16 {
        if io.is_some() {
            self.with_features
        } else {
            self.legacy
        }
    }
}

pub(super) const fn metadata_class(
    name: &'static [u8],
    version: u16,
) -> crate::MetadataClass<'static> {
    crate::MetadataClass {
        name,
        version,
        checksum: None,
    }
}
fn io_class(version: u16) -> crate::MetadataClass<'static> {
    crate::MetadataClass {
        name: b"ROOT::TIOFeatures",
        version,
        checksum: (version == 0).then_some(0x1aa12f10),
    }
}
pub(super) struct TreeClasses {
    classes: [crate::MetadataClass<'static>; 8],
    len: usize,
}

impl TreeClasses {
    pub(super) fn new(marker_version: u16, io_version: Option<u16>) -> Self {
        let array = metadata_class(b"TObjArray", 3);
        let classes = [
            metadata_class(b"TTree", TREE.version(io_version)),
            metadata_class(b"TNamed", 1),
            metadata_class(b"TObject", 1),
            metadata_class(b"TAttLine", 2),
            metadata_class(b"TAttFill", 2),
            metadata_class(b"TAttMarker", marker_version),
            io_version.map_or(array, io_class),
            array,
        ];
        Self {
            classes,
            len: if io_version.is_some() { 8 } else { 7 },
        }
    }

    pub(super) fn as_slice(&self) -> &[crate::MetadataClass<'static>] {
        &self.classes[..self.len]
    }
}

impl Metadata {
    pub(super) fn classes(&self) -> TreeClasses {
        TreeClasses::new(self.marker_version, self.io_version)
    }
}

impl Branch {
    pub(super) fn metadata_classes(
        self,
    ) -> impl Iterator<Item = crate::MetadataClass<'static>> + Clone {
        [
            metadata_class(b"TBranch", BRANCH.version(self.io_version)),
            metadata_class(b"TNamed", 1),
            metadata_class(b"TObject", 1),
            metadata_class(b"TAttFill", 2),
        ]
        .into_iter()
        .chain(self.io_version.map(io_class))
        .chain([metadata_class(b"TObjArray", 3)])
        .chain(
            [
                (self.leaf_classes != 0).then_some(metadata_class(b"TLeaf", 2)),
                self.object.then_some(metadata_class(b"TLeafObject", 4)),
                (self.leaf_classes & LEAF_C != 0).then_some(metadata_class(b"TLeafC", 1)),
                self.object.then_some(metadata_class(b"TBranchObject", 1)),
                self.element
                    .is_some()
                    .then_some(metadata_class(b"TBranchElement", 10)),
                (self.leaf_classes & LEAF_ELEMENT != 0)
                    .then_some(metadata_class(b"TLeafElement", 1)),
            ]
            .into_iter()
            .flatten(),
        )
        .chain(
            LeafClass::ALL
                .into_iter()
                .filter(move |class| class.mask() & self.leaf_classes != 0)
                .map(|class| metadata_class(class.name(), 1)),
        )
    }
}
