mod clones;
mod container;
mod object;

pub(crate) use self::clones::{DynamicClonesArrayData, decode_dynamic_clones_array};
pub(crate) use self::container::decode_dynamic_stl_value;
pub(crate) use self::object::{decode_dynamic_branch_object_body, decode_dynamic_object};

use crate::error::unsupported_root_class_version;
use crate::file::FileState;
use crate::rootio::payload::{ObjectCursor, ObjectFrame};
use crate::rootio::streamer::{StreamerElementSchema, StreamerRegistry, StreamerSchema};
use crate::{Error, ErrorContext, Result, UnsupportedKind};

struct DynamicCursor<'a> {
    cursor: ObjectCursor<'a>,
    object_class_name: String,
}

impl<'a> DynamicCursor<'a> {
    fn new(bytes: &'a [u8], base_offset: u64, object_class_name: String) -> Self {
        Self {
            cursor: ObjectCursor::new(bytes, base_offset),
            object_class_name,
        }
    }

    fn read_frame(
        &mut self,
        section: &'static str,
        field: &'static str,
        class_name: &str,
    ) -> Result<ObjectFrame> {
        self.cursor
            .read_frame(section, field, self.context_now(class_name))
    }

    fn finish_frame(
        &mut self,
        frame: ObjectFrame,
        what: &'static str,
        class_name: &str,
    ) -> Result<()> {
        self.cursor
            .finish_frame(frame, what, self.context_at(frame.start_offset, class_name))
    }

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        self.cursor
            .read_u8(section, self.context_now(&self.object_class_name))
    }

    fn read_i16(&mut self, section: &'static str) -> Result<i16> {
        self.cursor
            .read_i16(section, self.context_now(&self.object_class_name))
    }

    fn read_u16(&mut self, section: &'static str) -> Result<u16> {
        self.cursor
            .read_u16(section, self.context_now(&self.object_class_name))
    }

    fn read_i32(&mut self, section: &'static str) -> Result<i32> {
        self.cursor
            .read_i32(section, self.context_now(&self.object_class_name))
    }

    fn read_u32(&mut self, section: &'static str) -> Result<u32> {
        self.cursor
            .read_u32(section, self.context_now(&self.object_class_name))
    }

    fn read_i64(&mut self, section: &'static str) -> Result<i64> {
        self.cursor
            .read_i64(section, self.context_now(&self.object_class_name))
    }

    fn read_u64(&mut self, section: &'static str) -> Result<u64> {
        self.cursor
            .read_u64(section, self.context_now(&self.object_class_name))
    }

    fn read_f32(&mut self, section: &'static str) -> Result<f32> {
        self.cursor
            .read_f32(section, self.context_now(&self.object_class_name))
    }

    fn read_f64(&mut self, section: &'static str) -> Result<f64> {
        self.cursor
            .read_f64(section, self.context_now(&self.object_class_name))
    }

    fn read_tstring(&mut self, section: &'static str) -> Result<String> {
        self.cursor
            .read_tstring(section, false, self.context_now(&self.object_class_name))
    }

    fn offset(&self) -> u64 {
        self.cursor.offset()
    }

    fn context_at(&self, offset: u64, class_name: &str) -> ErrorContext {
        ErrorContext::default()
            .with_class_name(class_name.to_owned())
            .with_offset(offset)
    }

    fn context_now(&self, class_name: &str) -> ErrorContext {
        self.context_at(self.offset(), class_name)
    }

    fn context_for_field_at(
        &self,
        offset: u64,
        class_name: &str,
        field_name: Option<&str>,
    ) -> ErrorContext {
        let context = self.context_at(offset, class_name);
        match field_name {
            Some(field_name) => context.with_branch_path(field_name.to_owned()),
            None => context,
        }
    }

    fn context_for_field_now(&self, class_name: &str, field_name: Option<&str>) -> ErrorContext {
        self.context_for_field_at(self.offset(), class_name, field_name)
    }

    fn unsupported_feature(&self, name: &'static str, class_name: &str, field_name: &str) -> Error {
        Error::Unsupported {
            kind: UnsupportedKind::Feature { name },
            context: Box::new(
                self.context_now(class_name)
                    .with_class_name(class_name.to_owned())
                    .with_branch_path(field_name.to_owned()),
            ),
        }
    }

    fn read_tobject(&mut self, section: &'static str) -> Result<()> {
        self.cursor
            .read_tobject_header(section, self.context_now(&self.object_class_name))
    }
}

fn fixed_array_len(element: &StreamerElementSchema) -> usize {
    if element.array_dim() <= 0 && element.array_length() <= 0 {
        return 1;
    }

    if element.array_dim() <= 0 {
        return usize::try_from(element.array_length()).unwrap_or(1).max(1);
    }

    let max_index = element.max_index();
    let dims = usize::try_from(element.array_dim()).unwrap_or(0);
    let mut len = 1_usize;
    for index in max_index.iter().take(dims) {
        let dim = usize::try_from(*index).unwrap_or(0);
        if dim == 0 {
            return 1;
        }
        len = len.saturating_mul(dim);
    }
    len.max(1)
}

fn clones_array_uses_objectwise_layout(bytes: &[u8]) -> bool {
    if bytes.len() >= 4 {
        let mut header = [0_u8; 4];
        header.copy_from_slice(&bytes[..4]);
        if u32::from_be_bytes(header) & 0x4000_0000 != 0 {
            return true;
        }
    }

    if bytes.len() >= 5 && bytes[0] == 1 {
        let mut header = [0_u8; 4];
        header.copy_from_slice(&bytes[1..5]);
        return u32::from_be_bytes(header) & 0x4000_0000 != 0;
    }

    false
}

fn nested_class_name(element: &StreamerElementSchema) -> Option<&str> {
    let type_name = element.type_name().trim();
    let trimmed = type_name.trim_end_matches('*').trim();
    if trimmed.is_empty() || trimmed == "BASE" {
        None
    } else {
        Some(trimmed)
    }
}

fn parse_clones_array_element(declared: &str) -> (String, Option<i32>) {
    match declared.rsplit_once(';') {
        Some((class_name, version)) => (class_name.to_owned(), version.parse::<i32>().ok()),
        None => (declared.to_owned(), None),
    }
}

fn resolve_clones_array_schema<'a>(
    registry: &'a StreamerRegistry,
    class_name: &str,
    version: Option<i32>,
    offset: u64,
) -> Result<&'a StreamerSchema> {
    if let Some(version) = version {
        return registry.get_exact(class_name, version).ok_or_else(|| {
            unsupported_root_class_version(
                class_name,
                i16::try_from(version).unwrap_or(i16::MAX),
                registry.versions(class_name),
                None,
                ErrorContext::default()
                    .with_class_name(class_name.to_owned())
                    .with_class_version(i16::try_from(version).unwrap_or(i16::MAX))
                    .with_offset(offset),
            )
        });
    }

    resolve_latest_schema(registry, class_name).ok_or_else(|| {
        unsupported_root_class_version(
            class_name,
            0,
            registry.versions(class_name),
            None,
            ErrorContext::default()
                .with_class_name(class_name.to_owned())
                .with_offset(offset),
        )
    })
}

fn resolve_clones_array_decoder(
    state: &FileState,
    registry: &StreamerRegistry,
    class_name: &str,
    version: Option<i32>,
    offset: u64,
) -> Result<std::rc::Rc<dyn crate::codec::RootObjectDecoder>> {
    if let Some(version) = version {
        let version = i16::try_from(version).unwrap_or(i16::MAX);
        return state.user_decoder(class_name, version).ok_or_else(|| {
            unsupported_root_class_version(
                class_name,
                version,
                registry.versions(class_name),
                Some(state.user_decoder_versions(class_name)),
                ErrorContext::default()
                    .with_class_name(class_name.to_owned())
                    .with_class_version(version)
                    .with_offset(offset),
            )
        });
    }

    let versions = registry.versions(class_name).unwrap_or_default();
    state
        .user_decoder_for_versions(class_name, &versions)
        .map(|(_, decoder)| decoder)
        .ok_or_else(|| {
            unsupported_root_class_version(
                class_name,
                0,
                (!versions.is_empty()).then_some(versions),
                Some(state.user_decoder_versions(class_name))
                    .filter(|decoder_versions| !decoder_versions.is_empty()),
                ErrorContext::default()
                    .with_class_name(class_name.to_owned())
                    .with_offset(offset),
            )
        })
}

fn resolve_latest_schema<'a>(
    registry: &'a StreamerRegistry,
    class_name: &str,
) -> Option<&'a StreamerSchema> {
    registry
        .versions(class_name)
        .and_then(|versions| versions.last().copied())
        .and_then(|version| registry.get_exact(class_name, i32::from(version)))
}
