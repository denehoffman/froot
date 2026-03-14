use std::collections::HashMap;
use std::rc::Rc;

use crate::error::{unsupported_root_class_version, unsupported_root_class_with_streamers};
use crate::file::FileState;
use crate::root_object::CollectionObject;
use crate::root_object::decode::{
    CollectionDecodeBackend, CollectionFrame, read_collection_object_by_class,
};
use crate::tree::Tree;
use crate::{Error, ErrorContext, FormatErrorKind, Result, UnsupportedKind};

mod basket;
mod embedded;
mod metadata;

use metadata::{BranchRecord, LeafRecord, NamedFields};

const BYTE_COUNT_MASK: u32 = 0x4000_0000;
const CLASS_MASK: u32 = 0x8000_0000;
const NEW_CLASS_TAG: u32 = 0xffff_ffff;
const OBJECT_REFERENCED_BIT: u32 = 1 << 4;
const MAP_OFFSET: u32 = 2;
const ROOT_STREAMER_TSTRING: i32 = 65;
const ROOT_STREAMER_OBJECT: i32 = -1;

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

#[derive(Clone, Copy, Debug)]
struct Frame {
    end: usize,
    version: i16,
    start_offset: u64,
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
            "TList" | "TMap" | "TObjString" => {
                read_collection_object_by_class(self, class_name, section)
                    .map(ParsedObject::UserInfo)
            }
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

impl CollectionDecodeBackend for TreeCursor<'_> {
    fn read_collection_frame(
        &mut self,
        section: &'static str,
        class_name: &'static str,
    ) -> Result<CollectionFrame> {
        let frame = TreeCursor::read_frame(self, section, class_name)?;
        Ok(CollectionFrame {
            end: frame.end,
            version: frame.version,
            start_offset: frame.start_offset,
        })
    }

    fn finish_collection_frame(
        &mut self,
        frame: CollectionFrame,
        what: &'static str,
    ) -> Result<()> {
        TreeCursor::finish_frame(
            self,
            Frame {
                end: frame.end,
                version: frame.version,
                start_offset: frame.start_offset,
            },
            what,
        )
    }

    fn read_tobject_header(&mut self, section: &'static str) -> Result<()> {
        TreeCursor::read_tobject(self, section)
    }

    fn read_tstring(&mut self, section: &'static str) -> Result<String> {
        TreeCursor::read_tstring(self, section)
    }

    fn read_len_i32(&mut self, field: &'static str, section: &'static str) -> Result<usize> {
        TreeCursor::read_len_i32(self, field, section)
    }

    fn read_i32(&mut self, section: &'static str) -> Result<i32> {
        TreeCursor::read_i32(self, section)
    }

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        TreeCursor::read_u8(self, section)
    }

    fn skip(&mut self, len: usize, section: &'static str) -> Result<()> {
        TreeCursor::skip(self, len, section)
    }

    fn read_collection_object_any(
        &mut self,
        section: &'static str,
        what: &'static str,
        offset: u64,
    ) -> Result<Option<CollectionObject>> {
        let object = TreeCursor::read_object_any(self, section)?;
        TreeCursor::expect_user_info_object(self, object, what, offset)
    }

    fn unsupported_root_class(&self, class_name: &str) -> Error {
        unsupported_root_class_with_streamers(
            class_name,
            self.state.streamer_versions(class_name),
            self.context_now().with_class_name(class_name),
        )
    }

    fn unsupported_root_class_version(
        &self,
        class_name: &'static str,
        version: i16,
        offset: u64,
    ) -> Error {
        unsupported_root_class_version(
            class_name,
            version,
            self.state.streamer_versions(class_name),
            self.context_at(offset)
                .with_class_name(class_name)
                .with_class_version(version),
        )
    }

    fn unsupported_feature(&self, name: &'static str, offset: u64) -> Error {
        TreeCursor::unsupported_feature(self, name, offset)
    }
}
