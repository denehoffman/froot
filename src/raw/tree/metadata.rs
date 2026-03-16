use std::rc::Rc;

use super::*;
use crate::FormatErrorKind;
use crate::rootio::streamer::StreamerElementSchemaKind;
use crate::tree::{
    BasketMetadata, Branch, BranchHeader, PrimitiveKind, SplitFieldSpec, SplitObjectSpec,
    StringKind,
};

#[derive(Clone, Debug)]
pub(super) struct BranchRecord {
    pub(super) name: String,
    pub(super) title: String,
    pub(super) class_name: String,
    pub(super) object_class_name: Option<String>,
    pub(super) object_class_version: Option<i32>,
    pub(super) leaf: Option<LeafRecord>,
    pub(super) split_children: Vec<BranchRecord>,
    pub(super) uses_offset_layout: bool,
    pub(super) entry_count: u64,
    pub(super) baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
struct LeafBase {
    name: String,
    len: usize,
    is_unsigned: bool,
    counter_name: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) struct LeafRecord {
    pub(super) name: String,
    pub(super) kind: LeafKind,
    pub(super) len: usize,
    pub(super) counter_name: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum LeafKind {
    Primitive(PrimitiveKind),
    String(StringKind),
    Object,
}

#[derive(Clone, Debug)]
pub(super) struct NamedFields {
    pub(super) name: String,
    pub(super) title: String,
}

impl TreeCursor<'_> {
    pub(super) fn read_branch(&mut self, section: &'static str) -> Result<BranchRecord> {
        let frame = self.read_frame(section, "TBranch")?;
        self.expect_version("TBranch", frame, 13)?;

        let named = self.read_tnamed(section)?;
        self.read_att_fill(section)?;

        let _compress = self.read_i32(section)?;
        let _basket_size = self.read_i32(section)?;
        let entry_offset_len = self.read_i32(section)?;
        let write_basket = self.read_len_i32("TBranch::fWriteBasket", section)?;
        let _entry_number = self.read_i64(section)?;
        self.read_tio_features(section)?;
        let _offset = self.read_i32(section)?;
        let max_baskets = self.read_len_i32("TBranch::fMaxBaskets", section)?;
        let split_level = self.read_i32(section)?;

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

        let split_children = subbranches
            .into_iter()
            .filter_map(|object| match object {
                Some(ParsedObject::Branch(branch)) => Some(Ok(branch)),
                Some(ParsedObject::Leaf(_)) => Some(Err(self.unsupported_feature(
                    "direct leaf object in TBranch::fBranches",
                    frame.start_offset,
                ))),
                Some(ParsedObject::UserInfo(_)) => Some(Err(self.unsupported_feature(
                    "non-branch object in TBranch::fBranches",
                    frame.start_offset,
                ))),
                None => None,
            })
            .collect::<Result<Vec<_>>>()?;

        if split_level != 0 && !split_children.is_empty() {
            let mut leaf_objects = leaves.into_iter().flatten();
            let leaf = match leaf_objects.next() {
                Some(ParsedObject::Leaf(leaf)) => {
                    if leaf_objects.next().is_some() {
                        return Err(Error::Unsupported {
                            kind: UnsupportedKind::BranchShape {
                                description: format!(
                                    "branch `{}` with multiple leaves",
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
                    Some(leaf)
                }
                Some(ParsedObject::Branch(_)) | Some(ParsedObject::UserInfo(_)) => {
                    return Err(self.unsupported_feature(
                        "non-leaf object in split TBranch::fLeaves",
                        frame.start_offset,
                    ));
                }
                None => None,
            };
            return Ok(BranchRecord {
                name: named.name,
                title: named.title,
                class_name: "TBranch".to_owned(),
                object_class_name: None,
                object_class_version: None,
                leaf,
                split_children,
                uses_offset_layout: false,
                entry_count: entries,
                baskets: Vec::new(),
            });
        }

        if !split_children.is_empty() {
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
            object_class_name: None,
            object_class_version: None,
            leaf: Some(leaf),
            split_children: Vec::new(),
            uses_offset_layout: entry_offset_len != 0,
            entry_count: entries,
            baskets,
        })
    }

    pub(super) fn read_branch_element(&mut self, section: &'static str) -> Result<BranchRecord> {
        let frame = self.read_frame(section, "TBranchElement")?;
        self.expect_version("TBranchElement", frame, 10)?;

        let mut branch = self.read_branch(section)?;

        let element_class_name = self.read_tstring(section)?;
        let _parent_name = self.read_tstring(section)?;
        let _clones_name = self.read_tstring(section)?;
        let _checksum = self.read_u32(section)?;
        let class_version = self.read_i16(section)?;
        let _id = self.read_i32(section)?;
        let _branch_type = self.read_i32(section)?;
        let streamer_type = self.read_i32(section)?;
        let _maximum = self.read_i32(section)?;
        let branch_count = match self.read_object_any(section) {
            Ok(object) => object,
            Err(Error::Format {
                kind:
                    FormatErrorKind::InvalidOffset {
                        field: "object reference tag",
                        ..
                    },
                ..
            }) => None,
            Err(error) => return Err(error),
        };
        let branch_count2 = match self.read_object_any(section) {
            Ok(object) => object,
            Err(Error::Format {
                kind:
                    FormatErrorKind::InvalidOffset {
                        field: "object reference tag",
                        ..
                    },
                ..
            }) => None,
            Err(error) => return Err(error),
        };

        self.finish_frame(frame, "TBranchElement payload")?;

        let supports_count_linked_primitive_leaf = branch.split_children.is_empty()
            && branch.leaf.as_ref().is_some_and(|leaf| {
                leaf.counter_name.is_some() && matches!(leaf.kind, LeafKind::Primitive(_))
            });

        if (branch_count.is_some() || branch_count2.is_some())
            && !supports_count_linked_primitive_leaf
        {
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

        if branch.leaf.as_ref().is_some_and(|leaf| {
            leaf.counter_name.is_some() && !matches!(leaf.kind, LeafKind::Primitive(_))
        }) {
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

        if branch.split_children.is_empty()
            && (streamer_type == ROOT_STREAMER_TSTRING || element_class_name == "TString")
            && let Some(leaf) = branch.leaf.as_mut()
        {
            leaf.kind = LeafKind::String(StringKind::TString);
        }

        if branch.split_children.is_empty()
            && streamer_type == ROOT_STREAMER_STL
            && matches!(
                branch.leaf.as_ref().map(|leaf| leaf.kind),
                Some(LeafKind::Object)
            )
            && let Some(type_name) = self.resolve_split_stl_type_name(
                &element_class_name,
                i32::from(class_version),
                branch.name.as_str(),
            )
        {
            branch.object_class_name = Some(type_name);
            branch.object_class_version = None;
        }

        if !branch.split_children.is_empty() {
            branch.class_name = "TBranchElement".to_owned();
            branch.object_class_name = Some(
                self.resolve_split_child_type_name(
                    &element_class_name,
                    i32::from(class_version),
                    branch.name.as_str(),
                )
                .unwrap_or(element_class_name),
            );
            branch.object_class_version = Some(i32::from(class_version));
            return Ok(branch);
        }

        let leaf = branch
            .leaf
            .as_ref()
            .expect("non-split TBranchElement branches always carry a leaf");

        let supported = matches!(leaf.kind, LeafKind::String(StringKind::TString))
            || matches!(leaf.kind, LeafKind::Object | LeafKind::Primitive(_));

        if !supported {
            return Err(unsupported_root_class_with_streamers(
                &element_class_name,
                self.state.streamer_versions(&element_class_name),
                None,
                self.branch_context_at(frame.start_offset, &branch.name)
                    .with_class_version(frame.version),
            ));
        }

        Ok(BranchRecord {
            name: branch.name,
            title: branch.title,
            class_name: "TBranchElement".to_owned(),
            object_class_name: matches!(leaf.kind, LeafKind::Object).then(|| {
                branch
                    .object_class_name
                    .clone()
                    .unwrap_or(element_class_name.clone())
            }),
            object_class_version: matches!(leaf.kind, LeafKind::Object).then_some(
                branch
                    .object_class_version
                    .unwrap_or(i32::from(class_version)),
            ),
            leaf: branch.leaf,
            split_children: Vec::new(),
            uses_offset_layout: branch.uses_offset_layout,
            entry_count: branch.entry_count,
            baskets: branch.baskets,
        })
    }

    pub(super) fn read_branch_object(&mut self, section: &'static str) -> Result<BranchRecord> {
        let frame = self.read_frame(section, "TBranchObject")?;
        self.expect_version("TBranchObject", frame, 1)?;

        let branch = self.read_branch(section)?;
        let object_class_name = self.read_tstring(section)?;

        self.finish_frame(frame, "TBranchObject payload")?;

        let leaf = branch
            .leaf
            .as_ref()
            .expect("non-split TBranchObject branches always carry a leaf");

        if leaf.counter_name.is_some() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::BranchShape {
                    description: format!(
                        "object branch `{}` uses a count leaf we do not support",
                        branch.name
                    ),
                },
                context: Box::new(
                    self.branch_context_at(frame.start_offset, &branch.name)
                        .with_class_name("TBranchObject")
                        .with_class_version(frame.version),
                ),
            });
        }

        if leaf.len != 1 || !matches!(leaf.kind, LeafKind::Object) {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::BranchShape {
                    description: format!(
                        "object branch `{}` does not use the expected TLeafObject layout",
                        branch.name
                    ),
                },
                context: Box::new(
                    self.branch_context_at(frame.start_offset, &branch.name)
                        .with_class_name("TBranchObject")
                        .with_class_version(frame.version),
                ),
            });
        }

        Ok(BranchRecord {
            name: branch.name,
            title: branch.title,
            class_name: "TBranchObject".to_owned(),
            object_class_name: Some(object_class_name),
            object_class_version: None,
            leaf: branch.leaf,
            split_children: Vec::new(),
            uses_offset_layout: branch.uses_offset_layout,
            entry_count: branch.entry_count,
            baskets: branch.baskets,
        })
    }

    pub(super) fn read_leaf(
        &mut self,
        class_name: &str,
        section: &'static str,
    ) -> Result<LeafRecord> {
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

    pub(super) fn read_leaf_element(&mut self, section: &'static str) -> Result<LeafRecord> {
        let frame = self.read_frame(section, "leaf class buffer")?;
        self.expect_version("TLeafElement", frame, 1)?;

        let base = self.read_leaf_base(section, true)?;
        let _id = self.read_i32(section)?;
        let leaf_type = self.read_i32(section)?;

        self.finish_frame(frame, "leaf payload")?;

        let normalized_leaf_type = normalize_leaf_element_type_code(leaf_type);
        let kind = if leaf_type == ROOT_STREAMER_STL || normalized_leaf_type == ROOT_STREAMER_STL {
            LeafKind::Object
        } else {
            match normalized_leaf_type {
                1 => LeafKind::Primitive(PrimitiveKind::Int8),
                2 => LeafKind::Primitive(PrimitiveKind::Int16),
                3 => LeafKind::Primitive(PrimitiveKind::Int32),
                6 => LeafKind::Primitive(PrimitiveKind::Int32),
                5 => LeafKind::Primitive(PrimitiveKind::Float32),
                8 => LeafKind::Primitive(PrimitiveKind::Float64),
                11 => LeafKind::Primitive(PrimitiveKind::UInt8),
                12 => LeafKind::Primitive(PrimitiveKind::UInt16),
                13 => LeafKind::Primitive(PrimitiveKind::UInt32),
                16 => LeafKind::Primitive(PrimitiveKind::Int64),
                17 => LeafKind::Primitive(PrimitiveKind::UInt64),
                18 => LeafKind::Primitive(PrimitiveKind::Bool),
                ROOT_STREAMER_OBJECT => LeafKind::Object,
                ROOT_STREAMER_TSTRING => LeafKind::String(StringKind::TString),
                _other => {
                    return Err(Error::Unsupported {
                        kind: UnsupportedKind::LeafType {
                            root_type: format!("TLeafElement type {leaf_type}"),
                        },
                        context: Box::new(
                            self.branch_context_at(frame.start_offset, &base.name)
                                .with_class_name("TLeafElement")
                                .with_class_version(frame.version),
                        ),
                    });
                }
            }
        };

        Ok(LeafRecord {
            name: base.name,
            kind,
            len: base.len,
            counter_name: base.counter_name,
        })
    }

    pub(super) fn read_leaf_object(&mut self, section: &'static str) -> Result<LeafRecord> {
        let frame = self.read_frame(section, "leaf class buffer")?;
        self.expect_version("TLeafObject", frame, 4)?;

        let base = self.read_leaf_base(section, false)?;
        let _virtual = self.read_bool(section)?;

        self.finish_frame(frame, "leaf payload")?;

        Ok(LeafRecord {
            name: base.name,
            kind: LeafKind::Object,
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
        let leaf_count = match self.read_object_any(section) {
            Ok(object) => object,
            Err(Error::Format {
                kind:
                    FormatErrorKind::InvalidOffset {
                        field: "object reference tag",
                        ..
                    },
                ..
            }) => None,
            Err(error) => return Err(error),
        };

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
            None => infer_leaf_count_from_title(&named.name, &named.title),
        };

        let len = if raw_len == 0 || (raw_len < 0 && counter_name.is_some()) {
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

        Ok(LeafBase {
            name: named.name,
            len,
            is_unsigned,
            counter_name,
        })
    }
}

impl TreeCursor<'_> {
    fn resolve_split_stl_type_name(
        &self,
        parent_class_name: &str,
        parent_class_version: i32,
        branch_name: &str,
    ) -> Option<String> {
        let registry = self.state.streamer_registry().ok()?;
        let schema = registry
            .get_exact(parent_class_name, parent_class_version)
            .or_else(|| registry.get_latest(parent_class_name))?;
        let field_name = branch_name.rsplit('.').next()?;
        schema
            .elements()
            .iter()
            .find(|element| {
                element.name() == field_name
                    && matches!(
                        element.kind(),
                        StreamerElementSchemaKind::Stl { stl_type: 1, .. }
                    )
            })
            .map(|element| element.type_name().to_owned())
    }

    fn resolve_split_child_type_name(
        &self,
        parent_class_name: &str,
        parent_class_version: i32,
        branch_name: &str,
    ) -> Option<String> {
        let registry = self.state.streamer_registry().ok()?;
        let schema = registry
            .get_exact(parent_class_name, parent_class_version)
            .or_else(|| registry.get_latest(parent_class_name))?;
        let field_name = branch_name.rsplit('.').next()?;
        schema
            .elements()
            .iter()
            .find(|element| element.name() == field_name)
            .map(|element| element.type_name().to_owned())
    }
}

fn normalize_leaf_element_type_code(type_code: i32) -> i32 {
    match type_code {
        21 | 22 | 23 | 25 | 28 | 31 | 32 | 33 | 36 | 37 | 38 => type_code - 20,
        41 | 42 | 43 | 45 | 46 | 48 | 51 | 52 | 53 | 56 | 57 | 58 => type_code - 40,
        other => other,
    }
}

fn strip_fixed_array_suffix(name: &str) -> &str {
    let Some(open) = name.rfind('[') else {
        return name;
    };
    let Some(close_rel) = name[open..].find(']') else {
        return name;
    };
    let close = open + close_rel;
    if close != name.len() - 1 {
        return name;
    }
    let width = &name[(open + 1)..close];
    if width.is_empty() || !width.chars().all(|ch| ch.is_ascii_digit()) {
        return name;
    }
    &name[..open]
}

fn flatten_split_name(prefix: Option<&str>, name: &str) -> String {
    let stripped = strip_fixed_array_suffix(name);
    let Some(prefix) = prefix else {
        return strip_split_class_qualifiers(stripped).to_owned();
    };

    if stripped == prefix {
        return stripped.to_owned();
    }
    if let Some(remainder) = stripped
        .strip_prefix(prefix)
        .and_then(|remainder| remainder.strip_prefix('.'))
    {
        return format!("{prefix}.{}", strip_split_class_qualifiers(remainder));
    }

    if let Some(parent_suffix) = prefix.split_once('.').map(|(_, suffix)| suffix)
        && let Some(remainder) = stripped
            .strip_prefix(parent_suffix)
            .and_then(|remainder| remainder.strip_prefix('.'))
    {
        return format!("{prefix}.{}", strip_split_class_qualifiers(remainder));
    }

    let tail = prefix.rsplit('.').next().unwrap_or(prefix);
    let child_name = stripped
        .strip_prefix(tail)
        .and_then(|remainder| remainder.strip_prefix('.'))
        .unwrap_or(stripped);
    format!("{prefix}.{}", strip_split_class_qualifiers(child_name))
}

fn infer_leaf_count_from_title(name: &str, title: &str) -> Option<String> {
    let prefix = format!("{name}[");
    let remainder = title.strip_prefix(&prefix)?;
    let counter = remainder.strip_suffix(']')?;
    if counter.is_empty() {
        return None;
    }
    if counter.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    Some(counter.to_owned())
}

impl BranchRecord {
    pub(super) fn into_public(self, state: Rc<FileState>, tree_path: &str) -> Vec<Branch> {
        self.into_public_with_prefix(state, tree_path, None)
    }

    pub(super) fn collect_split_objects(self) -> Vec<SplitObjectSpec> {
        self.collect_split_objects_with_prefix(None)
    }

    fn collect_split_objects_with_prefix(self, prefix: Option<&str>) -> Vec<SplitObjectSpec> {
        let full_name =
            if let Some(prefix) = prefix.filter(|_| looks_like_split_base_wrapper(&self.name)) {
                prefix.to_owned()
            } else {
                flatten_split_name(prefix, &self.name)
            };
        if self.split_children.is_empty() {
            return Vec::new();
        }

        let mut fields = Vec::new();
        let mut nested = Vec::new();
        for child in self.split_children {
            let child_field_name = split_child_name(&full_name, &child.name);
            if child.split_children.is_empty() {
                let branch_name = flatten_split_name(Some(&full_name), &child.name);
                fields.push(SplitFieldSpec::leaf(child_field_name, branch_name));
            } else if looks_like_split_object_array(&child) {
                nested.extend(
                    child
                        .clone()
                        .collect_split_objects_with_prefix(Some(&full_name)),
                );
                let object = split_object_array_item_spec(
                    child.into_split_object_with_prefix(Some(&full_name)),
                );
                fields.push(SplitFieldSpec::object_array(child_field_name, object));
            } else if looks_like_split_base_wrapper(&child.name) {
                let mut objects = child.collect_split_objects_with_prefix(Some(&full_name));
                let base = objects.remove(0);
                fields.extend(base.fields().iter().cloned());
                nested.extend(objects);
            } else {
                nested.extend(
                    child
                        .clone()
                        .collect_split_objects_with_prefix(Some(&full_name)),
                );
                let object = child.into_split_object_with_prefix(Some(&full_name));
                fields.push(SplitFieldSpec::object(child_field_name, object));
            }
        }

        let mut objects = vec![SplitObjectSpec::new(
            full_name,
            self.title,
            self.object_class_name
                .unwrap_or_else(|| "ROOT split object".to_owned()),
            fields,
        )];
        objects.extend(nested);
        objects
    }

    fn into_split_object_with_prefix(self, prefix: Option<&str>) -> SplitObjectSpec {
        let full_name =
            if let Some(prefix) = prefix.filter(|_| looks_like_split_base_wrapper(&self.name)) {
                prefix.to_owned()
            } else {
                flatten_split_name(prefix, &self.name)
            };
        let mut fields = Vec::new();
        for child in self.split_children {
            let child_field_name = split_child_name(&full_name, &child.name);
            if child.split_children.is_empty() {
                let branch_name = flatten_split_name(Some(&full_name), &child.name);
                fields.push(SplitFieldSpec::leaf(child_field_name, branch_name));
            } else if looks_like_split_object_array(&child) {
                fields.push(SplitFieldSpec::object_array(
                    child_field_name,
                    split_object_array_item_spec(
                        child.into_split_object_with_prefix(Some(&full_name)),
                    ),
                ));
            } else if looks_like_split_base_wrapper(&child.name) {
                let base = child.into_split_object_with_prefix(Some(&full_name));
                fields.extend(base.fields().iter().cloned());
            } else {
                fields.push(SplitFieldSpec::object(
                    child_field_name,
                    child.into_split_object_with_prefix(Some(&full_name)),
                ));
            }
        }

        SplitObjectSpec::new(
            full_name,
            self.title,
            self.object_class_name
                .unwrap_or_else(|| "ROOT split object".to_owned()),
            fields,
        )
    }

    fn into_public_with_prefix(
        self,
        state: Rc<FileState>,
        tree_path: &str,
        prefix: Option<&str>,
    ) -> Vec<Branch> {
        let full_name =
            if let Some(prefix) = prefix.filter(|_| looks_like_split_base_wrapper(&self.name)) {
                prefix.to_owned()
            } else {
                flatten_split_name(prefix, &self.name)
            };

        if !self.split_children.is_empty() {
            return self
                .split_children
                .into_iter()
                .flat_map(|child| {
                    child.into_public_with_prefix(Rc::clone(&state), tree_path, Some(&full_name))
                })
                .collect();
        }

        let leaf = self
            .leaf
            .expect("non-split public branch records always carry a leaf");
        let counter_name = leaf.counter_name.as_deref().map(|counter_name| {
            flatten_split_name(
                full_name.rsplit_once('.').map(|(parent, _)| parent),
                counter_name,
            )
        });
        let header = BranchHeader::new(
            format!("{tree_path}/{full_name}"),
            full_name,
            self.title,
            self.class_name,
        );

        let branch = match (leaf.kind, counter_name) {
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
                leaf.len,
                self.uses_offset_layout,
                self.entry_count,
                self.baskets,
            ),
            (LeafKind::String(kind), None) => {
                Branch::from_string(state, header, kind, self.entry_count, self.baskets)
            }
            (LeafKind::String(_), Some(_)) => {
                unreachable!("string count leaves are rejected earlier")
            }
            (LeafKind::Object, None) => {
                if self.object_class_name.as_deref() == Some("TClonesArray") {
                    Branch::from_clones_array(state, header, self.entry_count, self.baskets)
                } else if let Some(object_class_name) = self.object_class_name {
                    Branch::from_object(
                        state,
                        header,
                        object_class_name,
                        self.object_class_version,
                        self.entry_count,
                        self.baskets,
                    )
                } else {
                    unreachable!("object leaf should always carry an object class name")
                }
            }
            (LeafKind::Object, Some(_)) => {
                unreachable!("object count leaves are rejected earlier")
            }
        };

        vec![branch]
    }
}

fn split_child_name(prefix: &str, name: &str) -> String {
    let stripped = strip_fixed_array_suffix(name);
    let tail = prefix.rsplit('.').next().unwrap_or(prefix);
    let child_name = stripped
        .strip_prefix(prefix)
        .and_then(|remainder| remainder.strip_prefix('.'))
        .or_else(|| {
            prefix
                .split_once('.')
                .map(|(_, suffix)| suffix)
                .and_then(|suffix| stripped.strip_prefix(suffix))
                .and_then(|remainder| remainder.strip_prefix('.'))
        })
        .or_else(|| {
            stripped
                .strip_prefix(tail)
                .and_then(|remainder| remainder.strip_prefix('.'))
        })
        .unwrap_or(stripped);
    strip_split_class_qualifiers(child_name).to_owned()
}

fn strip_split_class_qualifiers(mut name: &str) -> &str {
    while let Some((head, tail)) = name.split_once('.') {
        let looks_like_class = head.contains("::")
            || head
                .chars()
                .next()
                .map(|ch| ch.is_ascii_uppercase())
                .unwrap_or(false);
        if !looks_like_class {
            break;
        }
        name = tail;
    }
    name
}

fn looks_like_split_base_wrapper(name: &str) -> bool {
    strip_fixed_array_suffix(name)
        .chars()
        .next()
        .map(|ch| ch.is_ascii_uppercase())
        .unwrap_or(false)
        || name.contains("::")
}

fn looks_like_split_object_array(branch: &BranchRecord) -> bool {
    let Some(leaf) = branch.leaf.as_ref() else {
        return false;
    };
    leaf.counter_name.is_none()
        && leaf.name.ends_with('_')
        && !branch.split_children.is_empty()
        && branch.split_children.iter().all(|child| {
            child.split_children.is_empty()
                && child.leaf.as_ref().is_some_and(|child_leaf| {
                    child_leaf.counter_name.as_deref() == Some(leaf.name.as_str())
                })
        })
}

fn split_object_array_item_spec(mut object: SplitObjectSpec) -> SplitObjectSpec {
    if let Some(item_class_name) = vector_object_type_name(object.class_name()) {
        object = SplitObjectSpec::new(
            object.name().to_owned(),
            object.title().to_owned(),
            item_class_name.to_owned(),
            object.fields().to_vec(),
        );
    }
    object
}

fn vector_object_type_name(type_name: &str) -> Option<&str> {
    let trimmed = type_name.trim();
    let inner = trimmed
        .strip_prefix("vector<")
        .and_then(|rest| rest.strip_suffix('>'))?
        .trim();
    if inner.is_empty() || inner.starts_with("vector<") || is_builtin_vector_item(inner) {
        return None;
    }
    Some(inner)
}

fn is_builtin_vector_item(type_name: &str) -> bool {
    matches!(
        type_name,
        "bool"
            | "char"
            | "unsigned char"
            | "short"
            | "unsigned short"
            | "int"
            | "unsigned int"
            | "long long"
            | "unsigned long long"
            | "float"
            | "double"
            | "TString"
    )
}
