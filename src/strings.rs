use crate::wire::Wire;
use crate::{Error, MetadataClass};

pub(crate) const VERSION: u16 = 2;
pub(crate) const VALUE: &[u8] = b"value";

/// The ROOT class dictionary to use for a byte-preserving string value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringEncoding {
    StdString,
    TString,
}

impl StringEncoding {
    pub(crate) const ALL: [Self; 2] = [Self::StdString, Self::TString];

    pub(crate) const fn evidence(self) -> MetadataClass<'static> {
        let (name, checksum): (&[u8], _) = match self {
            Self::StdString => (b"string", 1852773892),
            Self::TString => (b"TString", 95257),
        };
        MetadataClass {
            name,
            version: VERSION,
            checksum: Some(checksum),
        }
    }

    pub(crate) fn named(name: &[u8]) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.evidence().name == name)
    }
}

/// The admitted value representations use ROOT's compact 8/32-bit length.
/// The surrounding class/leaf and the empty/terminator semantics are separate.
pub(crate) fn read_value<'a>(wire: &mut Wire<'a>) -> Result<&'a [u8], Error> {
    let first = wire.u8()?;
    let len = if first == u8::MAX {
        wire.count()?
    } else {
        usize::from(first)
    };
    wire.take(len)
}

pub(crate) fn prefix(length: usize) -> ([u8; 5], usize) {
    debug_assert!(length <= i32::MAX as usize);
    let mut bytes = [0; 5];
    if length < 255 {
        bytes[0] = length as u8;
        (bytes, 1)
    } else {
        bytes[0] = u8::MAX;
        bytes[1..].copy_from_slice(&(length as u32).to_be_bytes());
        (bytes, 5)
    }
}

pub(crate) fn utf8(bytes: &[u8]) -> Result<&str, Error> {
    std::str::from_utf8(bytes).map_err(|_| {
        Error::codec(
            crate::ErrorKind::InvalidRequest,
            "byte value is not valid UTF-8",
        )
    })
}
