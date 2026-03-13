use std::collections::HashMap;
use std::rc::Rc;

use crate::error::{unsupported_root_class_version, unsupported_root_class_with_streamers};
use crate::file::FileState;
use crate::root_object::CollectionObject;
use crate::rootio::streamer::{StreamerElementSchemaKind, StreamerSchema};
use crate::tree::{BasketMetadata, Branch, BranchHeader, PrimitiveKind, StringKind, Tree};
use crate::{Error, ErrorContext, FormatErrorKind, Result, UnsupportedKind};

const BYTE_COUNT_MASK: u32 = 0x4000_0000;
const CLASS_MASK: u32 = 0x8000_0000;
const NEW_CLASS_TAG: u32 = 0xffff_ffff;
const OBJECT_REFERENCED_BIT: u32 = 1 << 4;
const MAP_OFFSET: u32 = 2;
const ROOT_STREAMER_TSTRING: i32 = 65;
const ROOT_STREAMER_OBJECT: i32 = -1;

const ATT_MARKER_FIELDS: &[EmbeddedFieldSpec] = &[
    EmbeddedFieldSpec::new("fMarkerColor", EmbeddedFieldKind::I16),
    EmbeddedFieldSpec::new("fMarkerStyle", EmbeddedFieldKind::I16),
    EmbeddedFieldSpec::new("fMarkerSize", EmbeddedFieldKind::F32),
];

const TIO_FEATURES_FIELDS: &[EmbeddedFieldSpec] =
    &[EmbeddedFieldSpec::new("fIOBits", EmbeddedFieldKind::U8)];

pub(crate) fn decode_tree(
    payload: &[u8],
    offset: u64,
    displacement: u32,
    path: String,
    state: Rc<FileState>,
) -> Result<Tree> {
    let mut cursor = TreeCursor::new(payload, offset, displacement, path, state);
    cursor.read_tree()
}

#[derive(Clone, Debug)]
enum ParsedObject {
    Branch(BranchRecord),
    Leaf(LeafRecord),
    UserInfo(CollectionObject),
}

#[derive(Clone, Debug)]
struct BranchRecord {
    name: String,
    title: String,
    class_name: String,
    leaf: LeafRecord,
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
struct LeafBase {
    name: String,
    len: usize,
    is_unsigned: bool,
    counter_name: Option<String>,
}

#[derive(Clone, Debug)]
struct LeafRecord {
    name: String,
    kind: LeafKind,
    len: usize,
    counter_name: Option<String>,
}

#[derive(Clone, Copy, Debug)]
enum LeafKind {
    Primitive(PrimitiveKind),
    String(StringKind),
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    end: usize,
    version: i16,
    start_offset: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EmbeddedFieldSpec {
    name: &'static str,
    kind: EmbeddedFieldKind,
}

impl EmbeddedFieldSpec {
    const fn new(name: &'static str, kind: EmbeddedFieldKind) -> Self {
        Self { name, kind }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EmbeddedFieldKind {
    U8,
    I16,
    F32,
}

struct TreeCursor<'a> {
    bytes: &'a [u8],
    position: usize,
    base_offset: u64,
    displacement: u32,
    object_path: String,
    state: Rc<FileState>,
    class_map: HashMap<u32, String>,
    object_map: HashMap<u32, ParsedObject>,
}

impl<'a> TreeCursor<'a> {
    fn new(
        bytes: &'a [u8],
        base_offset: u64,
        displacement: u32,
        object_path: String,
        state: Rc<FileState>,
    ) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset,
            displacement,
            object_path,
            state,
            class_map: HashMap::new(),
            object_map: HashMap::new(),
        }
    }

    fn read_tree(&mut self) -> Result<Tree> {
        let frame = self.read_frame("TTree payload", "TTree")?;
        self.expect_version("TTree", frame, 20)?;

        let named = self.read_tnamed("TTree payload")?;
        self.read_att_line("TTree payload")?;
        self.read_att_fill("TTree payload")?;
        self.read_att_marker("TTree payload")?;

        let entry_count = self.read_u64_from_i64("TTree::fEntries", "TTree payload")?;
        let _tot_bytes = self.read_i64("TTree payload")?;
        let _zip_bytes = self.read_i64("TTree payload")?;
        let _saved_bytes = self.read_i64("TTree payload")?;
        let _flushed_bytes = self.read_i64("TTree payload")?;
        let _weight = self.read_f64("TTree payload")?;
        let _timer_interval = self.read_i32("TTree payload")?;
        let _scan_field = self.read_i32("TTree payload")?;
        let _update = self.read_i32("TTree payload")?;
        let _default_entry_offset_len = self.read_i32("TTree payload")?;
        let n_cluster_range = self.read_len_i32("TTree::fNClusterRange", "TTree payload")?;
        let _max_entries = self.read_i64("TTree payload")?;
        let _max_entry_loop = self.read_i64("TTree payload")?;
        let _max_virtual_size = self.read_i64("TTree payload")?;
        let _auto_save = self.read_i64("TTree payload")?;
        let _auto_flush = self.read_i64("TTree payload")?;
        let _estimate = self.read_i64("TTree payload")?;
        self.skip_i64_array(n_cluster_range, "TTree payload")?;
        self.skip_i64_array(n_cluster_range, "TTree payload")?;
        self.read_tio_features("TTree payload")?;

        let branch_objects = self.read_obj_array("TTree payload")?;
        let _leaf_objects = self.read_obj_array("TTree payload")?;
        let _aliases = self.read_object_any("TTree payload")?;
        self.skip_tarray_d("TTree payload")?;
        self.skip_tarray_i("TTree payload")?;
        let _tree_index = self.read_object_any("TTree payload")?;
        let _friends = self.read_object_any("TTree payload")?;
        let user_info = self.read_object_any("TTree payload")?;
        let _branch_ref = self.read_object_any("TTree payload")?;

        self.finish_frame(frame, "TTree payload")?;

        let branches = branch_objects
            .into_iter()
            .filter_map(|object| match object {
                Some(ParsedObject::Branch(branch)) => Some(Ok(branch)),
                Some(ParsedObject::Leaf(_)) => Some(Err(self.unsupported_feature(
                    "direct leaf object in TTree::fBranches",
                    frame.start_offset,
                ))),
                Some(ParsedObject::UserInfo(_)) => Some(Err(self.unsupported_feature(
                    "non-branch object in TTree::fBranches",
                    frame.start_offset,
                ))),
                None => None,
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .map(|branch| branch.into_public(Rc::clone(&self.state), &self.object_path))
            .collect();

        let user_info = match user_info {
            Some(ParsedObject::UserInfo(object)) => object.into_list_items().ok_or_else(|| {
                self.unsupported_feature("non-list object in TTree::fUserInfo", frame.start_offset)
            })?,
            Some(ParsedObject::Branch(_)) | Some(ParsedObject::Leaf(_)) => {
                return Err(self.unsupported_feature(
                    "non-user-info object in TTree::fUserInfo",
                    frame.start_offset,
                ));
            }
            None => Vec::new(),
        };

        Ok(Tree::new(
            self.object_path.clone(),
            named.name,
            named.title,
            entry_count,
            user_info,
            branches,
        ))
    }

    fn read_branch(&mut self, section: &'static str) -> Result<BranchRecord> {
        let frame = self.read_frame(section, "TBranch")?;
        self.expect_version("TBranch", frame, 13)?;

        let named = self.read_tnamed(section)?;
        self.read_att_fill(section)?;

        let _compress = self.read_i32(section)?;
        let _basket_size = self.read_i32(section)?;
        let _entry_offset_len = self.read_i32(section)?;
        let write_basket = self.read_len_i32("TBranch::fWriteBasket", section)?;
        let _entry_number = self.read_i64(section)?;
        self.read_tio_features(section)?;
        let _offset = self.read_i32(section)?;
        let max_baskets = self.read_len_i32("TBranch::fMaxBaskets", section)?;
        let split_level = self.read_i32(section)?;

        if split_level != 0 {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::SplitObjectLayout,
                context: Box::new(
                    self.branch_context_at(frame.start_offset, &named.name)
                        .with_class_name("TBranch")
                        .with_class_version(frame.version),
                ),
            });
        }

        let entries = self.read_u64_from_i64("TBranch::fEntries", section)?;
        let _first_entry = self.read_i64(section)?;
        let _tot_bytes = self.read_i64(section)?;
        let _zip_bytes = self.read_i64(section)?;

        let subbranches = self.read_obj_array(section)?;
        let leaves = self.read_obj_array(section)?;
        let baskets = self.read_obj_array(section)?;
        let basket_bytes =
            self.read_u32_array_field("TBranch::fBasketBytes", max_baskets, section)?;
        let basket_entry =
            self.read_u64_array_field("TBranch::fBasketEntry", max_baskets, section)?;
        let basket_seek =
            self.read_u64_array_field("TBranch::fBasketSeek", max_baskets, section)?;
        let _file_name = self.read_tstring(section)?;

        self.finish_frame(frame, "TBranch payload")?;

        if subbranches.iter().any(Option::is_some) {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::SplitObjectLayout,
                context: Box::new(
                    self.branch_context_at(frame.start_offset, &named.name)
                        .with_class_name("TBranch")
                        .with_class_version(frame.version),
                ),
            });
        }

        if baskets.iter().any(Option::is_some) {
            return Err(self.unsupported_feature(
                "in-memory basket objects in TBranch::fBaskets",
                frame.start_offset,
            ));
        }

        let mut leaf_objects = leaves.into_iter().flatten();
        let Some(ParsedObject::Leaf(leaf)) = leaf_objects.next() else {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::BranchShape {
                    description: format!("branch `{}` without a leaf", named.name),
                },
                context: Box::new(
                    self.branch_context_at(frame.start_offset, &named.name)
                        .with_class_name("TBranch")
                        .with_class_version(frame.version),
                ),
            });
        };

        if leaf_objects.next().is_some() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::BranchShape {
                    description: format!("branch `{}` with multiple leaves", named.name),
                },
                context: Box::new(
                    self.branch_context_at(frame.start_offset, &named.name)
                        .with_class_name("TBranch")
                        .with_class_version(frame.version),
                ),
            });
        }

        if leaf.counter_name.is_some() && leaf.len != 1 {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::BranchShape {
                    description: format!(
                        "branch `{}` uses a count leaf with fixed-size elements",
                        named.name
                    ),
                },
                context: Box::new(
                    self.branch_context_at(frame.start_offset, &named.name)
                        .with_class_name("TBranch")
                        .with_class_version(frame.version),
                ),
            });
        }

        if leaf.counter_name.is_some() && matches!(leaf.kind, LeafKind::String(_)) {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::BranchShape {
                    description: format!(
                        "branch `{}` uses a count leaf on a string branch",
                        named.name
                    ),
                },
                context: Box::new(
                    self.branch_context_at(frame.start_offset, &named.name)
                        .with_class_name("TBranch")
                        .with_class_version(frame.version),
                ),
            });
        }

        let baskets = self.build_baskets(
            frame,
            write_basket,
            entries,
            &basket_bytes,
            &basket_entry,
            &basket_seek,
        )?;

        Ok(BranchRecord {
            name: named.name,
            title: named.title,
            class_name: "TBranch".to_owned(),
            leaf,
            entry_count: entries,
            baskets,
        })
    }

    fn read_branch_element(&mut self, section: &'static str) -> Result<BranchRecord> {
        let frame = self.read_frame(section, "TBranchElement")?;
        self.expect_version("TBranchElement", frame, 10)?;

        let branch = self.read_branch(section)?;

        let element_class_name = self.read_tstring(section)?;
        let _parent_name = self.read_tstring(section)?;
        let _clones_name = self.read_tstring(section)?;
        let _checksum = self.read_u32(section)?;
        let _class_version = self.read_i16(section)?;
        let _id = self.read_i32(section)?;
        let _branch_type = self.read_i32(section)?;
        let _streamer_type = self.read_i32(section)?;
        let _maximum = self.read_i32(section)?;
        let branch_count = self.read_object_any(section)?;
        let branch_count2 = self.read_object_any(section)?;

        self.finish_frame(frame, "TBranchElement payload")?;

        if branch_count.is_some() || branch_count2.is_some() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::BranchShape {
                    description: format!(
                        "branch `{}` uses branch-count metadata we do not support",
                        branch.name
                    ),
                },
                context: Box::new(
                    self.branch_context_at(frame.start_offset, &branch.name)
                        .with_class_name("TBranchElement")
                        .with_class_version(frame.version),
                ),
            });
        }

        if branch.leaf.counter_name.is_some() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::BranchShape {
                    description: format!(
                        "branch `{}` uses a count leaf on an object-style branch",
                        branch.name
                    ),
                },
                context: Box::new(
                    self.branch_context_at(frame.start_offset, &branch.name)
                        .with_class_name("TBranchElement")
                        .with_class_version(frame.version),
                ),
            });
        }

        if !matches!(branch.leaf.kind, LeafKind::String(StringKind::TString))
            || element_class_name != "TString"
        {
            return Err(unsupported_root_class_with_streamers(
                &element_class_name,
                self.state.streamer_versions(&element_class_name),
                self.branch_context_at(frame.start_offset, &branch.name)
                    .with_class_version(frame.version),
            ));
        }

        Ok(BranchRecord {
            name: branch.name,
            title: branch.title,
            class_name: "TBranchElement".to_owned(),
            leaf: branch.leaf,
            entry_count: branch.entry_count,
            baskets: branch.baskets,
        })
    }

    fn read_leaf(&mut self, class_name: &str, section: &'static str) -> Result<LeafRecord> {
        let frame = self.read_frame(section, "leaf class buffer")?;
        self.expect_version(class_name, frame, 1)?;

        let base = self.read_leaf_base(section, false)?;
        let kind = match class_name {
            "TLeafB" => {
                let _minimum = self.read_u8(section)?;
                let _maximum = self.read_u8(section)?;
                if base.is_unsigned {
                    LeafKind::Primitive(PrimitiveKind::UInt8)
                } else {
                    LeafKind::Primitive(PrimitiveKind::Int8)
                }
            }
            "TLeafS" => {
                let _minimum = self.read_i16(section)?;
                let _maximum = self.read_i16(section)?;
                if base.is_unsigned {
                    LeafKind::Primitive(PrimitiveKind::UInt16)
                } else {
                    LeafKind::Primitive(PrimitiveKind::Int16)
                }
            }
            "TLeafI" => {
                let _minimum = self.read_i32(section)?;
                let _maximum = self.read_i32(section)?;
                if base.is_unsigned {
                    LeafKind::Primitive(PrimitiveKind::UInt32)
                } else {
                    LeafKind::Primitive(PrimitiveKind::Int32)
                }
            }
            "TLeafL" => {
                let _minimum = self.read_i64(section)?;
                let _maximum = self.read_i64(section)?;
                if base.is_unsigned {
                    LeafKind::Primitive(PrimitiveKind::UInt64)
                } else {
                    LeafKind::Primitive(PrimitiveKind::Int64)
                }
            }
            "TLeafO" => {
                let _minimum = self.read_bool(section)?;
                let _maximum = self.read_bool(section)?;
                LeafKind::Primitive(PrimitiveKind::Bool)
            }
            "TLeafF" => {
                let _minimum = self.read_f32(section)?;
                let _maximum = self.read_f32(section)?;
                LeafKind::Primitive(PrimitiveKind::Float32)
            }
            "TLeafD" => {
                let _minimum = self.read_f64(section)?;
                let _maximum = self.read_f64(section)?;
                LeafKind::Primitive(PrimitiveKind::Float64)
            }
            "TLeafC" => {
                let _minimum = self.read_i32(section)?;
                let _maximum = self.read_i32(section)?;
                LeafKind::String(StringKind::CString)
            }
            other => {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::LeafType {
                        root_type: other.to_owned(),
                    },
                    context: Box::new(
                        self.context_at(frame.start_offset)
                            .with_class_name(other)
                            .with_class_version(frame.version),
                    ),
                });
            }
        };

        self.finish_frame(frame, "leaf payload")?;

        Ok(LeafRecord {
            name: base.name,
            kind,
            len: base.len,
            counter_name: base.counter_name,
        })
    }

    fn read_leaf_element(&mut self, section: &'static str) -> Result<LeafRecord> {
        let frame = self.read_frame(section, "leaf class buffer")?;
        self.expect_version("TLeafElement", frame, 1)?;

        let base = self.read_leaf_base(section, true)?;
        let _id = self.read_i32(section)?;
        let leaf_type = self.read_i32(section)?;

        self.finish_frame(frame, "leaf payload")?;

        let kind = match leaf_type {
            // `TLeafElement` may report `-1` for unsplit object-style branches and rely
            // on the enclosing `TBranchElement` class name to identify the concrete type.
            ROOT_STREAMER_OBJECT | ROOT_STREAMER_TSTRING => LeafKind::String(StringKind::TString),
            other => {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::LeafType {
                        root_type: format!("TLeafElement type {other}"),
                    },
                    context: Box::new(
                        self.branch_context_at(frame.start_offset, &base.name)
                            .with_class_name("TLeafElement")
                            .with_class_version(frame.version),
                    ),
                });
            }
        };

        Ok(LeafRecord {
            name: base.name,
            kind,
            len: base.len,
            counter_name: base.counter_name,
        })
    }

    fn read_leaf_base(
        &mut self,
        section: &'static str,
        allow_zero_len_type: bool,
    ) -> Result<LeafBase> {
        let frame = self.read_frame(section, "TLeaf")?;
        self.expect_version("TLeaf", frame, 2)?;

        let named = self.read_tnamed(section)?;
        let raw_len = self.read_i32(section)?;
        let len_type = self.read_i32(section)?;
        let _offset = self.read_i32(section)?;
        let _is_range = self.read_bool(section)?;
        let is_unsigned = self.read_bool(section)?;
        let leaf_count = self.read_object_any(section)?;

        self.finish_frame(frame, "TLeaf payload")?;

        if len_type < 0 || (!allow_zero_len_type && len_type == 0) {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field: "TLeaf::fLenType",
                    value: i64::from(len_type),
                },
                self.context_at(frame.start_offset),
            ));
        }

        let len = if raw_len == 0 {
            1
        } else {
            usize::try_from(raw_len).map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidLength {
                        field: "TLeaf::fLen",
                        value: i64::from(raw_len),
                    },
                    self.context_at(frame.start_offset),
                )
            })?
        };

        let counter_name = match leaf_count {
            Some(ParsedObject::Leaf(leaf)) => Some(leaf.name),
            Some(ParsedObject::Branch(_)) | Some(ParsedObject::UserInfo(_)) => {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::BranchShape {
                        description: format!("leaf `{}` uses a non-leaf count object", named.name),
                    },
                    context: Box::new(
                        self.branch_context_at(frame.start_offset, &named.name)
                            .with_class_name("TLeaf")
                            .with_class_version(frame.version),
                    ),
                });
            }
            None => None,
        };

        Ok(LeafBase {
            name: named.name,
            len,
            is_unsigned,
            counter_name,
        })
    }

    fn build_baskets(
        &self,
        frame: Frame,
        write_basket: usize,
        entries: u64,
        basket_bytes: &[u32],
        basket_entry: &[u64],
        basket_seek: &[u64],
    ) -> Result<Vec<BasketMetadata>> {
        if write_basket > basket_bytes.len()
            || write_basket >= basket_entry.len()
            || write_basket > basket_seek.len()
        {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.context_at(frame.start_offset),
            ));
        }

        if entries == 0 {
            return Ok(Vec::new());
        }

        let mut baskets = Vec::with_capacity(write_basket);
        for index in 0..write_basket {
            let compressed_bytes = basket_bytes[index];
            let first_entry = basket_entry[index];
            let next_entry = basket_entry
                .get(index + 1)
                .copied()
                .filter(|entry| *entry != 0 || index + 1 == write_basket)
                .unwrap_or(entries);
            let seek_key = basket_seek[index];

            if compressed_bytes == 0
                || seek_key == 0
                || next_entry <= first_entry
                || next_entry > entries
            {
                return Err(Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    self.context_at(frame.start_offset),
                ));
            }

            baskets.push(BasketMetadata::new(
                seek_key,
                compressed_bytes,
                first_entry,
                next_entry - first_entry,
            ));
        }

        if baskets
            .last()
            .is_none_or(|basket| basket.end_entry() != entries)
        {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.context_at(frame.start_offset),
            ));
        }

        Ok(baskets)
    }

    fn read_tnamed(&mut self, section: &'static str) -> Result<NamedFields> {
        let frame = self.read_frame(section, "TNamed")?;
        self.expect_version("TNamed", frame, 1)?;
        self.read_tobject(section)?;
        let name = self.read_tstring(section)?;
        let title = self.read_tstring(section)?;
        self.finish_frame(frame, "TNamed payload")?;
        Ok(NamedFields { name, title })
    }

    fn read_tobject(&mut self, section: &'static str) -> Result<()> {
        let _version = self.read_u16(section)?;
        let _unique_id = self.read_u32(section)?;
        let bits = self.read_u32(section)?;
        if bits & OBJECT_REFERENCED_BIT != 0 {
            let _pid = self.read_u16(section)?;
        }
        Ok(())
    }

    fn read_att_line(&mut self, section: &'static str) -> Result<()> {
        let frame = self.read_frame(section, "TAttLine")?;
        self.expect_version("TAttLine", frame, 2)?;
        let _color = self.read_i16(section)?;
        let _style = self.read_i16(section)?;
        let _width = self.read_i16(section)?;
        self.finish_frame(frame, "TAttLine payload")
    }

    fn read_att_fill(&mut self, section: &'static str) -> Result<()> {
        let frame = self.read_frame(section, "TAttFill")?;
        self.expect_version("TAttFill", frame, 2)?;
        let _color = self.read_i16(section)?;
        let _style = self.read_i16(section)?;
        self.finish_frame(frame, "TAttFill payload")
    }

    fn read_att_marker(&mut self, section: &'static str) -> Result<()> {
        let frame = self.read_frame(section, "TAttMarker")?;
        if frame.version == 3 {
            let _color = self.read_i16(section)?;
            let _style = self.read_i16(section)?;
            let _size = self.read_f32(section)?;
            return self.finish_frame(frame, "TAttMarker payload");
        }

        self.read_embedded_class_with_streamer_fallback(
            section,
            "TAttMarker",
            frame,
            ATT_MARKER_FIELDS,
            "TAttMarker payload",
        )
    }

    fn read_tio_features(&mut self, section: &'static str) -> Result<()> {
        let next = self.peek_u32(section)?;
        if next & BYTE_COUNT_MASK == 0 {
            let version_offset = self.offset();
            let version = self.read_i16(section)?;
            if version != 0 {
                return Err(unsupported_root_class_version(
                    "ROOT::TIOFeatures",
                    version,
                    self.state.streamer_versions("ROOT::TIOFeatures"),
                    self.context_at(version_offset)
                        .with_class_name("ROOT::TIOFeatures")
                        .with_class_version(version),
                ));
            }
        }

        let frame = self.read_frame(section, "ROOT::TIOFeatures")?;
        if frame.version == 0 {
            let _checksum = self.read_u32(section)?;
            let _bits = self.read_u8(section)?;
            return self.finish_frame(frame, "ROOT::TIOFeatures payload");
        }

        self.read_embedded_class_with_streamer_fallback(
            section,
            "ROOT::TIOFeatures",
            frame,
            TIO_FEATURES_FIELDS,
            "ROOT::TIOFeatures payload",
        )
    }

    fn read_obj_array(&mut self, section: &'static str) -> Result<Vec<Option<ParsedObject>>> {
        let frame = self.read_frame(section, "TObjArray")?;
        self.expect_version("TObjArray", frame, 3)?;
        self.read_tobject(section)?;
        let _name = self.read_tstring(section)?;
        let nobjects = self.read_len_i32("TObjArray::nobjects", section)?;
        let _lower_bound = self.read_i32(section)?;
        let mut objects = Vec::with_capacity(nobjects);
        for _ in 0..nobjects {
            objects.push(self.read_object_any(section)?);
        }
        self.finish_frame(frame, "TObjArray payload")?;
        Ok(objects)
    }

    fn read_tlist(&mut self, section: &'static str) -> Result<CollectionObject> {
        let frame = self.read_frame(section, "TList")?;
        self.expect_version("TList", frame, 5)?;
        self.read_tobject(section)?;
        let name = self.read_tstring(section)?;
        let nobjects = self.read_len_i32("TList::nobjects", section)?;
        let mut items = Vec::with_capacity(nobjects);
        for _ in 0..nobjects {
            let object = self.read_object_any(section)?;
            if let Some(object) =
                self.expect_user_info_object(object, "TList entry", frame.start_offset)?
            {
                items.push(object);
            }
            let nch = self.read_u8(section)?;
            let option_len = if nch == u8::MAX {
                self.read_len_i32("TList option length", section)?
            } else {
                usize::from(nch)
            };
            self.skip(option_len, section)?;
        }
        self.finish_frame(frame, "TList payload")?;
        Ok(CollectionObject::list(name, items))
    }

    fn read_tobj_string(&mut self, section: &'static str) -> Result<CollectionObject> {
        let frame = self.read_frame(section, "TObjString")?;
        if frame.version < 1 {
            return Err(unsupported_root_class_version(
                "TObjString",
                frame.version,
                self.state.streamer_versions("TObjString"),
                self.context_at(frame.start_offset)
                    .with_class_name("TObjString")
                    .with_class_version(frame.version),
            ));
        }

        self.read_tobject(section)?;
        let string = self.read_tstring(section)?;
        self.finish_frame(frame, "TObjString payload")?;
        Ok(CollectionObject::obj_string(string))
    }

    fn read_tmap(&mut self, section: &'static str) -> Result<CollectionObject> {
        let frame = self.read_frame(section, "TMap")?;
        if !(1..=3).contains(&frame.version) {
            return Err(unsupported_root_class_version(
                "TMap",
                frame.version,
                self.state.streamer_versions("TMap"),
                self.context_at(frame.start_offset)
                    .with_class_name("TMap")
                    .with_class_version(frame.version),
            ));
        }
        let mut name = String::from("TMap");
        if frame.version > 2 {
            self.read_tobject(section)?;
        }
        if frame.version > 1 {
            name = self.read_tstring(section)?;
        }
        let nobjects = self.read_len_i32("TMap::fNobjects", section)?;
        let mut entries = Vec::with_capacity(nobjects);
        for _ in 0..nobjects {
            let raw_key = self.read_object_any(section)?;
            let key = self
                .expect_user_info_object(raw_key, "TMap key", frame.start_offset)?
                .ok_or_else(|| self.unsupported_feature("null TMap key", frame.start_offset))?;
            let raw_value = self.read_object_any(section)?;
            let value = self
                .expect_user_info_object(raw_value, "TMap value", frame.start_offset)?
                .ok_or_else(|| self.unsupported_feature("null TMap value", frame.start_offset))?;
            entries.push((key, value));
        }
        self.finish_frame(frame, "TMap payload")?;
        Ok(CollectionObject::map(name, entries))
    }

    fn skip_tarray_i(&mut self, section: &'static str) -> Result<()> {
        if self.peek_u32(section)? & BYTE_COUNT_MASK == 0 {
            let len = self.read_len_i32("TArrayI::fN", section)?;
            return self.skip_i32_array(len, section);
        }

        let frame = self.read_frame(section, "TArrayI")?;
        self.expect_version("TArrayI", frame, 1)?;
        let len = self.read_len_i32("TArrayI::fN", section)?;
        self.skip_i32_array(len, section)?;
        self.finish_frame(frame, "TArrayI payload")
    }

    fn skip_tarray_d(&mut self, section: &'static str) -> Result<()> {
        if self.peek_u32(section)? & BYTE_COUNT_MASK == 0 {
            let len = self.read_len_i32("TArrayD::fN", section)?;
            return self.skip_f64_array(len, section);
        }

        let frame = self.read_frame(section, "TArrayD")?;
        self.expect_version("TArrayD", frame, 1)?;
        let len = self.read_len_i32("TArrayD::fN", section)?;
        self.skip_f64_array(len, section)?;
        self.finish_frame(frame, "TArrayD payload")
    }

    fn read_object_any(&mut self, section: &'static str) -> Result<Option<ParsedObject>> {
        let wrapper_start = self.relative_offset()?;
        let first = self.read_u32(section)?;
        let (frame_end, tag) = if first & BYTE_COUNT_MASK != 0 && first != NEW_CLASS_TAG {
            let remaining = usize::try_from(first & !BYTE_COUNT_MASK).map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidLength {
                        field: "object byte count",
                        value: i64::MAX,
                    },
                    self.context_now(),
                )
            })?;
            let end = self.position.checked_add(remaining).ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidLength {
                        field: "object byte count",
                        value: i64::MAX,
                    },
                    self.context_now(),
                )
            })?;
            if end > self.bytes.len() {
                return Err(Error::format(
                    FormatErrorKind::Truncated { section },
                    self.context_now(),
                ));
            }
            (Some(end), self.read_u32(section)?)
        } else {
            (None, first)
        };

        if tag == 0 {
            if let Some(end) = frame_end {
                self.position = end;
            }
            return Ok(None);
        }

        if tag & CLASS_MASK == 0 {
            let object = self.object_map.get(&tag).cloned().ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidOffset {
                        field: "object reference tag",
                        value: u64::from(tag),
                    },
                    self.context_now(),
                )
            })?;
            if let Some(end) = frame_end
                && self.position != end
            {
                return Err(Error::format(
                    FormatErrorKind::ImpossibleRange {
                        what: "object reference payload length",
                    },
                    self.context_now(),
                ));
            }
            return Ok(Some(object));
        }

        let class_name = if tag == NEW_CLASS_TAG {
            let class_name = self.read_cstring(section)?;
            let class_tag = wrapper_start
                .checked_add(self.displacement)
                .and_then(|start| start.checked_add(4))
                .and_then(|start| start.checked_add(MAP_OFFSET))
                .ok_or_else(|| {
                    Error::format(
                        FormatErrorKind::InvalidOffset {
                            field: "class reference tag",
                            value: u64::from(wrapper_start),
                        },
                        self.context_now(),
                    )
                })?;
            self.class_map.insert(class_tag, class_name.clone());
            class_name
        } else {
            let class_tag = tag & !CLASS_MASK;
            self.class_map.get(&class_tag).cloned().ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidOffset {
                        field: "class reference tag",
                        value: u64::from(class_tag),
                    },
                    self.context_now(),
                )
            })?
        };

        let object = self.read_object_by_class(&class_name, section)?;
        let object_tag = wrapper_start
            .checked_add(self.displacement)
            .and_then(|start| start.checked_add(MAP_OFFSET))
            .ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidOffset {
                        field: "object reference tag",
                        value: u64::from(wrapper_start),
                    },
                    self.context_now(),
                )
            })?;
        self.object_map.insert(object_tag, object.clone());

        if let Some(end) = frame_end
            && self.position != end
        {
            return Err(Error::format(
                FormatErrorKind::ImpossibleRange {
                    what: "object payload length",
                },
                self.context_now(),
            ));
        }

        Ok(Some(object))
    }

    fn read_object_by_class(
        &mut self,
        class_name: &str,
        section: &'static str,
    ) -> Result<ParsedObject> {
        match class_name {
            "TBranch" => self.read_branch(section).map(ParsedObject::Branch),
            "TBranchElement" => self.read_branch_element(section).map(ParsedObject::Branch),
            "TBranchObject" => Err(Error::Unsupported {
                kind: UnsupportedKind::SplitObjectLayout,
                context: Box::new(self.context_now().with_class_name(class_name)),
            }),
            "TLeafB" | "TLeafS" | "TLeafI" | "TLeafL" | "TLeafO" | "TLeafF" | "TLeafD"
            | "TLeafC" => self.read_leaf(class_name, section).map(ParsedObject::Leaf),
            "TLeafElement" => self.read_leaf_element(section).map(ParsedObject::Leaf),
            "TList" => self.read_tlist(section).map(ParsedObject::UserInfo),
            "TMap" => self.read_tmap(section).map(ParsedObject::UserInfo),
            "TObjString" => self.read_tobj_string(section).map(ParsedObject::UserInfo),
            other => Err(unsupported_root_class_with_streamers(
                other,
                self.state.streamer_versions(other),
                self.context_now().with_class_name(other),
            )),
        }
    }

    fn expect_user_info_object(
        &self,
        object: Option<ParsedObject>,
        what: &'static str,
        offset: u64,
    ) -> Result<Option<CollectionObject>> {
        match object {
            Some(ParsedObject::UserInfo(object)) => Ok(Some(object)),
            Some(ParsedObject::Branch(_)) | Some(ParsedObject::Leaf(_)) => {
                Err(self.unsupported_feature(what, offset))
            }
            None => Ok(None),
        }
    }

    fn read_frame(&mut self, section: &'static str, field: &'static str) -> Result<Frame> {
        let start_offset = self.offset();
        let byte_count = self.read_u32(section)?;
        if byte_count & BYTE_COUNT_MASK == 0 {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(byte_count),
                },
                self.context_at(start_offset),
            ));
        }

        let remaining = usize::try_from(byte_count & !BYTE_COUNT_MASK).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                self.context_at(start_offset),
            )
        })?;
        let end = self.position.checked_add(remaining).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                self.context_at(start_offset),
            )
        })?;
        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                self.context_at(start_offset),
            ));
        }

        let version = self.read_i16(section)?;
        Ok(Frame {
            end,
            version,
            start_offset,
        })
    }

    fn finish_frame(&mut self, frame: Frame, what: &'static str) -> Result<()> {
        if self.position != frame.end {
            return Err(Error::format(
                FormatErrorKind::ImpossibleRange { what },
                self.context_at(frame.start_offset),
            ));
        }
        Ok(())
    }

    fn expect_version(&self, class_name: &str, frame: Frame, expected: i16) -> Result<()> {
        if frame.version != expected {
            return Err(unsupported_root_class_version(
                class_name,
                frame.version,
                self.state.streamer_versions(class_name),
                self.context_at(frame.start_offset)
                    .with_class_name(class_name)
                    .with_class_version(frame.version),
            ));
        }
        Ok(())
    }

    fn read_embedded_class_with_streamer_fallback(
        &mut self,
        section: &'static str,
        class_name: &'static str,
        frame: Frame,
        fields: &[EmbeddedFieldSpec],
        payload_name: &'static str,
    ) -> Result<()> {
        let schema = self.lookup_embedded_schema(class_name, frame)?;
        if !schema_supports_embedded_fields(&schema, fields) {
            return Err(unsupported_root_class_version(
                class_name,
                frame.version,
                self.state.streamer_versions(class_name),
                self.context_at(frame.start_offset)
                    .with_class_name(class_name)
                    .with_class_version(frame.version),
            ));
        }

        for field in fields {
            self.read_embedded_field(*field, section)?;
        }

        self.finish_frame(frame, payload_name)
    }

    fn lookup_embedded_schema(
        &self,
        class_name: &'static str,
        frame: Frame,
    ) -> Result<StreamerSchema> {
        let registry = self
            .state
            .streamer_registry()
            .map_err(|error| error.with_context(self.context_at(frame.start_offset)))?;

        registry
            .get_exact(class_name, i32::from(frame.version))
            .cloned()
            .ok_or_else(|| {
                unsupported_root_class_version(
                    class_name,
                    frame.version,
                    self.state.streamer_versions(class_name),
                    self.context_at(frame.start_offset)
                        .with_class_name(class_name)
                        .with_class_version(frame.version),
                )
            })
    }

    fn read_embedded_field(
        &mut self,
        field: EmbeddedFieldSpec,
        section: &'static str,
    ) -> Result<()> {
        match field.kind {
            EmbeddedFieldKind::U8 => {
                let _value = self.read_u8(section)?;
            }
            EmbeddedFieldKind::I16 => {
                let _value = self.read_i16(section)?;
            }
            EmbeddedFieldKind::F32 => {
                let _value = self.read_f32(section)?;
            }
        }

        Ok(())
    }

    fn skip(&mut self, len: usize, section: &'static str) -> Result<()> {
        let _bytes = self.read_bytes(len, section)?;
        Ok(())
    }

    fn skip_i32_array(&mut self, len: usize, section: &'static str) -> Result<()> {
        self.skip(len.saturating_mul(std::mem::size_of::<i32>()), section)
    }

    fn skip_i64_array(&mut self, len: usize, section: &'static str) -> Result<()> {
        self.skip(len.saturating_mul(std::mem::size_of::<i64>()), section)
    }

    fn skip_f64_array(&mut self, len: usize, section: &'static str) -> Result<()> {
        self.skip(len.saturating_mul(std::mem::size_of::<f64>()), section)
    }

    fn read_bool(&mut self, section: &'static str) -> Result<bool> {
        Ok(self.read_u8(section)? != 0)
    }

    fn read_array_flag(&mut self, field: &'static str, section: &'static str) -> Result<bool> {
        let flag = self.read_u8(section)?;
        if flag > 1 {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(flag),
                },
                self.context_now(),
            ));
        }
        Ok(flag != 0)
    }

    fn read_u32_array_field(
        &mut self,
        field: &'static str,
        len: usize,
        section: &'static str,
    ) -> Result<Vec<u32>> {
        if !self.read_array_flag(field, section)? {
            return Ok(vec![0; len]);
        }

        let mut values = Vec::with_capacity(len);
        for _ in 0..len {
            values.push(self.read_u32(section)?);
        }
        Ok(values)
    }

    fn read_u64_array_field(
        &mut self,
        field: &'static str,
        len: usize,
        section: &'static str,
    ) -> Result<Vec<u64>> {
        if !self.read_array_flag(field, section)? {
            return Ok(vec![0; len]);
        }

        let mut values = Vec::with_capacity(len);
        for _ in 0..len {
            values.push(self.read_u64_from_i64(field, section)?);
        }
        Ok(values)
    }

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        let bytes = self.read_array::<1>(section)?;
        Ok(bytes[0])
    }

    fn read_i16(&mut self, section: &'static str) -> Result<i16> {
        Ok(self.read_u16(section)? as i16)
    }

    fn read_u16(&mut self, section: &'static str) -> Result<u16> {
        let bytes = self.read_array::<2>(section)?;
        Ok(u16::from_be_bytes(bytes))
    }

    fn read_i32(&mut self, section: &'static str) -> Result<i32> {
        let bytes = self.read_array::<4>(section)?;
        Ok(i32::from_be_bytes(bytes))
    }

    fn read_u32(&mut self, section: &'static str) -> Result<u32> {
        let bytes = self.read_array::<4>(section)?;
        Ok(u32::from_be_bytes(bytes))
    }

    fn peek_u32(&self, section: &'static str) -> Result<u32> {
        let end = self.position.checked_add(4).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "buffer cursor position",
                    value: i64::MAX,
                },
                self.context_now(),
            )
        })?;
        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                self.context_now(),
            ));
        }
        let mut array = [0_u8; 4];
        array.copy_from_slice(&self.bytes[self.position..end]);
        Ok(u32::from_be_bytes(array))
    }

    fn read_i64(&mut self, section: &'static str) -> Result<i64> {
        let bytes = self.read_array::<8>(section)?;
        Ok(i64::from_be_bytes(bytes))
    }

    fn read_f32(&mut self, section: &'static str) -> Result<f32> {
        Ok(f32::from_bits(self.read_u32(section)?))
    }

    fn read_f64(&mut self, section: &'static str) -> Result<f64> {
        let bytes = self.read_array::<8>(section)?;
        Ok(f64::from_bits(u64::from_be_bytes(bytes)))
    }

    fn read_u64_from_i64(&mut self, field: &'static str, section: &'static str) -> Result<u64> {
        let value = self.read_i64(section)?;
        u64::try_from(value).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength { field, value },
                self.context_now(),
            )
        })
    }

    fn read_len_i32(&mut self, field: &'static str, section: &'static str) -> Result<usize> {
        let value = self.read_i32(section)?;
        usize::try_from(value).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(value),
                },
                self.context_now(),
            )
        })
    }

    fn read_tstring(&mut self, section: &'static str) -> Result<String> {
        let len = self.read_u8(section)?;
        let len = if len == u8::MAX {
            usize::try_from(self.read_u32(section)?).map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidLength {
                        field: "TString length",
                        value: i64::MAX,
                    },
                    self.context_now(),
                )
            })?
        } else {
            usize::from(len)
        };

        if len == 0 {
            return Ok(String::new());
        }

        let bytes = self.read_bytes(len, section)?;
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        std::str::from_utf8(&bytes[..end])
            .map(str::to_owned)
            .map_err(|_| Error::format(FormatErrorKind::InvalidUtf8, self.context_now()))
    }

    fn read_cstring(&mut self, section: &'static str) -> Result<String> {
        let start = self.position;
        let end = self.bytes[start..]
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| {
                Error::format(FormatErrorKind::Truncated { section }, self.context_now())
            })?;
        let end = start + end;
        let bytes = &self.bytes[start..end];
        self.position = end + 1;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| Error::format(FormatErrorKind::InvalidUtf8, self.context_now()))
    }

    fn read_bytes(&mut self, len: usize, section: &'static str) -> Result<&'a [u8]> {
        let end = self.position.checked_add(len).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "buffer cursor position",
                    value: i64::MAX,
                },
                self.context_now(),
            )
        })?;

        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                self.context_now(),
            ));
        }

        let bytes = &self.bytes[self.position..end];
        self.position = end;
        Ok(bytes)
    }

    fn read_array<const N: usize>(&mut self, section: &'static str) -> Result<[u8; N]> {
        let bytes = self.read_bytes(N, section)?;
        let mut array = [0_u8; N];
        array.copy_from_slice(bytes);
        Ok(array)
    }

    fn offset(&self) -> u64 {
        self.base_offset + u64::try_from(self.position).unwrap_or(u64::MAX)
    }

    fn relative_offset(&self) -> Result<u32> {
        u32::try_from(self.position).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidOffset {
                    field: "buffer cursor position",
                    value: u64::MAX,
                },
                self.context_now(),
            )
        })
    }

    fn context_now(&self) -> ErrorContext {
        self.context_at(self.offset())
    }

    fn context_at(&self, offset: u64) -> ErrorContext {
        ErrorContext::default()
            .with_object_path(self.object_path.clone())
            .with_offset(offset)
    }

    fn branch_context_at(&self, offset: u64, branch_name: &str) -> ErrorContext {
        self.context_at(offset)
            .with_branch_path(format!("{}/{}", self.object_path, branch_name))
    }

    fn unsupported_feature(&self, name: &'static str, offset: u64) -> Error {
        Error::Unsupported {
            kind: UnsupportedKind::Feature { name },
            context: Box::new(self.context_at(offset)),
        }
    }
}

fn schema_supports_embedded_fields(schema: &StreamerSchema, fields: &[EmbeddedFieldSpec]) -> bool {
    if schema.elements().len() != fields.len() {
        return false;
    }

    schema
        .elements()
        .iter()
        .zip(fields.iter())
        .all(|(element, field)| {
            matches!(element.kind(), StreamerElementSchemaKind::BasicType)
                && element.array_dim() == 0
                && element.array_length() == 0
                && element.name() == field.name
                && embedded_field_type_name(field.kind)
                    == normalize_root_type_name(element.type_name())
        })
}

fn embedded_field_type_name(kind: EmbeddedFieldKind) -> &'static str {
    match kind {
        EmbeddedFieldKind::U8 => "unsigned char",
        EmbeddedFieldKind::I16 => "short",
        EmbeddedFieldKind::F32 => "float",
    }
}

fn normalize_root_type_name(type_name: &str) -> &str {
    match type_name {
        "UChar_t" => "unsigned char",
        "Short_t" => "short",
        "Float_t" => "float",
        other => other,
    }
}

#[derive(Clone, Debug)]
struct NamedFields {
    name: String,
    title: String,
}

impl BranchRecord {
    fn into_public(self, state: Rc<FileState>, tree_path: &str) -> Branch {
        let header = BranchHeader::new(
            format!("{tree_path}/{}", self.name),
            self.name,
            self.title,
            self.class_name,
        );

        match (self.leaf.kind, self.leaf.counter_name) {
            (LeafKind::Primitive(primitive), Some(counter_name)) => Branch::from_jagged(
                state,
                header,
                primitive,
                counter_name,
                self.entry_count,
                self.baskets,
            ),
            (LeafKind::Primitive(primitive), None) => Branch::from_primitive(
                state,
                header,
                primitive,
                self.leaf.len,
                self.entry_count,
                self.baskets,
            ),
            (LeafKind::String(kind), None) => {
                Branch::from_string(state, header, kind, self.entry_count, self.baskets)
            }
            (LeafKind::String(_), Some(_)) => {
                unreachable!("string count leaves are rejected earlier")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ATT_MARKER_FIELDS, TIO_FEATURES_FIELDS, schema_supports_embedded_fields};
    use crate::rootio::streamer::{StreamerElementSchema, StreamerSchema};

    #[test]
    fn embedded_schema_matches_att_marker_v2_layout() {
        let schema = StreamerSchema::for_test(
            "TAttMarker",
            2,
            vec![
                StreamerElementSchema::basic_type_for_test("fMarkerColor", "short"),
                StreamerElementSchema::basic_type_for_test("fMarkerStyle", "short"),
                StreamerElementSchema::basic_type_for_test("fMarkerSize", "float"),
            ],
        );

        assert!(schema_supports_embedded_fields(&schema, ATT_MARKER_FIELDS));
    }

    #[test]
    fn embedded_schema_matches_tio_features_v1_layout() {
        let schema = StreamerSchema::for_test(
            "ROOT::TIOFeatures",
            1,
            vec![StreamerElementSchema::basic_type_for_test(
                "fIOBits",
                "unsigned char",
            )],
        );

        assert!(schema_supports_embedded_fields(
            &schema,
            TIO_FEATURES_FIELDS
        ));
    }

    #[test]
    fn embedded_schema_rejects_incompatible_field_layout() {
        let schema = StreamerSchema::for_test(
            "TAttMarker",
            2,
            vec![
                StreamerElementSchema::basic_type_for_test("fMarkerColor", "short"),
                StreamerElementSchema::basic_type_for_test("fMarkerStyle", "short"),
                StreamerElementSchema::basic_type_for_test("fMarkerSize", "double"),
            ],
        );

        assert!(!schema_supports_embedded_fields(&schema, ATT_MARKER_FIELDS));
    }
}
