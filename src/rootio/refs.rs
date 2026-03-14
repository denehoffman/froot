use std::cell::RefCell;
use std::collections::HashMap;

use crate::{Error, ErrorContext, FormatErrorKind, Result};

pub(crate) const BYTE_COUNT_MASK: u32 = 0x4000_0000;
pub(crate) const CLASS_MASK: u32 = 0x8000_0000;
pub(crate) const NEW_CLASS_TAG: u32 = 0xffff_ffff;
pub(crate) const MAP_OFFSET: u32 = 2;

pub(crate) trait ReadObjectRefBackend {
    fn read_object_ref_u32(&mut self, section: &'static str) -> Result<u32>;
    fn read_object_ref_cstring(&mut self, section: &'static str) -> Result<String>;
    fn read_object_ref_relative_offset(&self) -> Result<u32>;
    fn read_object_ref_position(&self) -> usize;
    fn set_object_ref_position(&mut self, position: usize);
    fn read_object_ref_len(&self) -> usize;
    fn object_ref_context(&self) -> ErrorContext;
}

#[derive(Clone, Debug)]
pub(crate) struct ObjectRefState<T> {
    class_map: RefCell<HashMap<u32, String>>,
    object_map: RefCell<HashMap<u32, T>>,
}

impl<T> Default for ObjectRefState<T> {
    fn default() -> Self {
        Self {
            class_map: RefCell::new(HashMap::new()),
            object_map: RefCell::new(HashMap::new()),
        }
    }
}

impl<T: Clone> ObjectRefState<T> {
    pub(crate) fn read_object_any<B, F>(
        &self,
        displacement: u32,
        backend: &mut B,
        section: &'static str,
        mut read_object_by_class: F,
    ) -> Result<Option<T>>
    where
        B: ReadObjectRefBackend,
        F: FnMut(&mut B, &str, &'static str) -> Result<T>,
    {
        let wrapper_start = backend.read_object_ref_relative_offset()?;
        let first = backend.read_object_ref_u32(section)?;
        let (frame_end, tag) = if first & BYTE_COUNT_MASK != 0 && first != NEW_CLASS_TAG {
            let remaining = usize::try_from(first & !BYTE_COUNT_MASK).map_err(|_| {
                self.format_error(
                    backend,
                    FormatErrorKind::InvalidLength {
                        field: "object byte count",
                        value: i64::MAX,
                    },
                )
            })?;
            let end = backend
                .read_object_ref_position()
                .checked_add(remaining)
                .ok_or_else(|| {
                    self.format_error(
                        backend,
                        FormatErrorKind::InvalidLength {
                            field: "object byte count",
                            value: i64::MAX,
                        },
                    )
                })?;
            if end > backend.read_object_ref_len() {
                return Err(self.format_error(backend, FormatErrorKind::Truncated { section }));
            }
            (Some(end), backend.read_object_ref_u32(section)?)
        } else {
            (None, first)
        };

        if tag == 0 {
            if let Some(end) = frame_end {
                backend.set_object_ref_position(end);
            }
            return Ok(None);
        }

        if tag & CLASS_MASK == 0 {
            let object = self.object_map.borrow().get(&tag).cloned().ok_or_else(|| {
                self.format_error(
                    backend,
                    FormatErrorKind::InvalidOffset {
                        field: "object reference tag",
                        value: u64::from(tag),
                    },
                )
            })?;
            if let Some(end) = frame_end
                && backend.read_object_ref_position() != end
            {
                return Err(self.format_error(
                    backend,
                    FormatErrorKind::ImpossibleRange {
                        what: "object reference payload length",
                    },
                ));
            }
            return Ok(Some(object));
        }

        let class_name = if tag == NEW_CLASS_TAG {
            let class_name = backend.read_object_ref_cstring(section)?;
            let class_tag = self.reference_tag(
                backend,
                wrapper_start,
                displacement,
                4,
                "class reference tag",
            )?;
            self.class_map
                .borrow_mut()
                .insert(class_tag, class_name.clone());
            class_name
        } else {
            let class_tag = tag & !CLASS_MASK;
            self.class_map
                .borrow()
                .get(&class_tag)
                .cloned()
                .ok_or_else(|| {
                    self.format_error(
                        backend,
                        FormatErrorKind::InvalidOffset {
                            field: "class reference tag",
                            value: u64::from(class_tag),
                        },
                    )
                })?
        };

        let object = read_object_by_class(backend, &class_name, section)?;
        let object_tag = self.reference_tag(
            backend,
            wrapper_start,
            displacement,
            0,
            "object reference tag",
        )?;
        self.object_map
            .borrow_mut()
            .insert(object_tag, object.clone());

        if let Some(end) = frame_end
            && backend.read_object_ref_position() != end
        {
            return Err(self.format_error(
                backend,
                FormatErrorKind::ImpossibleRange {
                    what: "object payload length",
                },
            ));
        }

        Ok(Some(object))
    }

    fn reference_tag<B: ReadObjectRefBackend>(
        &self,
        backend: &B,
        wrapper_start: u32,
        displacement: u32,
        extra: u32,
        field: &'static str,
    ) -> Result<u32> {
        wrapper_start
            .checked_add(displacement)
            .and_then(|start| start.checked_add(extra))
            .and_then(|start| start.checked_add(MAP_OFFSET))
            .ok_or_else(|| {
                self.format_error(
                    backend,
                    FormatErrorKind::InvalidOffset {
                        field,
                        value: u64::from(wrapper_start),
                    },
                )
            })
    }

    fn format_error<B: ReadObjectRefBackend>(&self, backend: &B, kind: FormatErrorKind) -> Error {
        Error::format(kind, backend.object_ref_context())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WriteClassRef {
    tag: u32,
}

impl WriteClassRef {
    pub(crate) fn new(wrapper_offset: u32) -> Self {
        Self {
            tag: wrapper_offset.saturating_add(4).saturating_add(MAP_OFFSET),
        }
    }

    pub(crate) fn object_any_tag(self) -> u32 {
        CLASS_MASK | self.tag
    }
}
