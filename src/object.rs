use crate::directory::Directory;
use crate::dynamic::DynamicObject;
use crate::tree::Tree;
use crate::{Error, ErrorContext, FormatErrorKind, Result};

const BYTE_COUNT_MASK: u32 = 0x4000_0000;
const OBJECT_REFERENCED_BIT: u32 = 1 << 4;

/// Decoded ROOT object.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Object {
    /// Decoded `TNamed`.
    Named(NamedObject),
    /// Decoded `TDirectoryFile`.
    Directory(Directory),
    /// Decoded `TTree`.
    Tree(Tree),
    /// Dynamically decoded object described by `TStreamerInfo`.
    Dynamic(DynamicObject),
}

impl Object {
    /// Returns the ROOT class name of the decoded object.
    #[must_use]
    pub fn class_name(&self) -> &str {
        match self {
            Self::Named(_) => "TNamed",
            Self::Directory(_) => "TDirectoryFile",
            Self::Tree(_) => "TTree",
            Self::Dynamic(object) => object.class_name(),
        }
    }

    /// Returns the decoded object name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Named(named) => named.name(),
            Self::Directory(directory) => directory.name(),
            Self::Tree(tree) => tree.name(),
            Self::Dynamic(object) => object.name(),
        }
    }

    /// Returns the decoded object title.
    #[must_use]
    pub fn title(&self) -> &str {
        match self {
            Self::Named(named) => named.title(),
            Self::Directory(directory) => directory.title(),
            Self::Tree(tree) => tree.title(),
            Self::Dynamic(object) => object.title(),
        }
    }

    /// Returns the decoded `TNamed` view when the object is a `TNamed`.
    #[must_use]
    pub fn as_named(&self) -> Option<&NamedObject> {
        match self {
            Self::Named(named) => Some(named),
            Self::Directory(_) | Self::Tree(_) | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TDirectoryFile` view when the object is a directory.
    #[must_use]
    pub fn as_directory(&self) -> Option<&Directory> {
        match self {
            Self::Named(_) | Self::Tree(_) | Self::Dynamic(_) => None,
            Self::Directory(directory) => Some(directory),
        }
    }

    /// Returns the decoded `TTree` view when the object is a `TTree`.
    #[must_use]
    pub fn as_tree(&self) -> Option<&Tree> {
        match self {
            Self::Named(_) | Self::Directory(_) | Self::Dynamic(_) => None,
            Self::Tree(tree) => Some(tree),
        }
    }

    /// Returns the dynamically decoded view when the object is schema-driven.
    #[must_use]
    pub fn as_dynamic(&self) -> Option<&DynamicObject> {
        match self {
            Self::Named(_) | Self::Directory(_) | Self::Tree(_) => None,
            Self::Dynamic(object) => Some(object),
        }
    }
}

/// Decoded `TNamed` object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedObject {
    name: String,
    title: String,
}

impl NamedObject {
    /// Returns the object name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the object title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }
}

pub(crate) fn decode_tnamed(payload: &[u8], offset: u64) -> Result<Object> {
    let mut cursor = BufferCursor::new(payload, offset);
    let byte_count = cursor.read_u32("TNamed payload")?;
    if byte_count & BYTE_COUNT_MASK == 0 {
        return Err(Error::format(
            FormatErrorKind::InvalidLength {
                field: "TNamed byte count",
                value: i64::from(byte_count),
            },
            ErrorContext::default().with_offset(offset),
        ));
    }

    let remaining = usize::try_from(byte_count & !BYTE_COUNT_MASK).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidLength {
                field: "TNamed byte count",
                value: i64::MAX,
            },
            ErrorContext::default().with_offset(offset),
        )
    })?;

    let total_len = remaining.checked_add(4).ok_or_else(|| {
        Error::format(
            FormatErrorKind::InvalidLength {
                field: "TNamed payload length",
                value: i64::MAX,
            },
            ErrorContext::default().with_offset(offset),
        )
    })?;

    if total_len > payload.len() {
        return Err(Error::format(
            FormatErrorKind::Truncated {
                section: "TNamed payload",
            },
            ErrorContext::default().with_offset(offset),
        ));
    }

    let _named_version = cursor.read_u16("TNamed payload")?;
    let _tobject_version = cursor.read_u16("TNamed payload")?;
    let _unique_id = cursor.read_u32("TNamed payload")?;
    let bits = cursor.read_u32("TNamed payload")?;
    if bits & OBJECT_REFERENCED_BIT != 0 {
        cursor.skip(2, "TNamed payload")?;
    }

    let name = cursor.read_tstring("TNamed payload")?;
    let title = cursor.read_tstring("TNamed payload")?;

    Ok(Object::Named(NamedObject { name, title }))
}

struct BufferCursor<'a> {
    bytes: &'a [u8],
    position: usize,
    base_offset: u64,
}

impl<'a> BufferCursor<'a> {
    fn new(bytes: &'a [u8], base_offset: u64) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset,
        }
    }

    fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        let bytes = self.read_array::<1>(section)?;
        Ok(bytes[0])
    }

    fn read_u16(&mut self, section: &'static str) -> Result<u16> {
        let bytes = self.read_array::<2>(section)?;
        Ok(u16::from_be_bytes(bytes))
    }

    fn read_u32(&mut self, section: &'static str) -> Result<u32> {
        let bytes = self.read_array::<4>(section)?;
        Ok(u32::from_be_bytes(bytes))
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
                    ErrorContext::default().with_offset(self.offset()),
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
            .map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidUtf8,
                    ErrorContext::default().with_offset(self.offset()),
                )
            })
    }

    fn skip(&mut self, len: usize, section: &'static str) -> Result<()> {
        let _ = self.read_bytes(len, section)?;
        Ok(())
    }

    fn read_bytes(&mut self, len: usize, section: &'static str) -> Result<&'a [u8]> {
        let end = self.position.checked_add(len).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "buffer cursor position",
                    value: i64::MAX,
                },
                ErrorContext::default().with_offset(self.offset()),
            )
        })?;

        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                ErrorContext::default().with_offset(self.offset()),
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
}
