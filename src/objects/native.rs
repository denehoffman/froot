//! ROOT values with their own wire layouts. One codec is used for a standalone
//! key and for the same value embedded in a larger object.
use super::{BoundObject, NamedObject, codec, declaration::Class, plots::Values};
use crate::io::ByteSource;
use crate::resources::BudgetArray;
use crate::wire::{Encoder, Wire};
use crate::{Directory, EncoderRegistry, Error, ErrorKind, KeyDescriptor, MemoryBudget};
use std::io::{self, Seek, Write};

mod arrays;
mod collections;
pub use collections::*;
mod compound;
mod dictionaries;
mod fields;
mod star_dictionaries;
pub use compound::*;
mod index;
pub use index::TTreeIndex;
mod matrix;
#[cfg(test)]
mod tests;
mod vectors;

pub use arrays::*;
pub use fields::*;
pub use matrix::*;
pub use vectors::*;

pub(in crate::objects) struct Input<'a> {
    budget: MemoryBudget,
    pointers: &'a mut crate::objects::plots::Pointers,
}

const MAX_DEPTH: usize = 16;

impl Input<'_> {
    fn nested<T>(
        &mut self,
        w: &mut Wire<'_>,
        parse: impl FnOnce(&mut Wire<'_>, &mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.pointers.depth >= MAX_DEPTH {
            return Err(w.unsupported("ROOT object nesting limit"));
        }
        self.pointers.depth += 1;
        let previous = std::mem::take(&mut self.pointers.height);
        let value = parse(w, self);
        self.pointers.height = previous.max(1 + self.pointers.height);
        self.pointers.depth -= 1;
        value
    }
}

type Visit<'a> = dyn FnMut(&'static Class) -> Result<(), Error> + 'a;

pub(crate) fn dictionary(name: &[u8]) -> &'static Class {
    dictionaries::CLASSES
        .iter()
        .chain(star_dictionaries::CLASSES)
        .find(|class| class.name == name)
        .expect("built-in ROOT dictionary")
}

pub(in crate::objects) trait Model: Sized {
    const NEEDS_CATALOG: bool = false;
    const NAME: &'static [u8];
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error>;
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()>;
    fn validate(&self) -> Result<(), Error> {
        Ok(())
    }
    fn visit(&self, visit: &mut Visit<'_>) -> Result<(), Error> {
        visit(dictionary(Self::NAME))
    }
}

impl<T: Model> NamedObject for T {}
impl<T: Model> codec::Codec for T {
    const CLASS: &'static [u8] = T::NAME;
    fn read<S: ByteSource>(
        directory: &Directory<'_, S>,
        key: &KeyDescriptor<'_>,
    ) -> Result<Self, Error> {
        let bytes = directory.named_object_payload(key, T::NAME)?;
        let mut pointers = crate::objects::plots::Pointers::new(key.key_bytes() as usize);
        if T::NEEDS_CATALOG {
            pointers.catalog = Some(directory.member_catalog()?);
        }
        let mut input = Input {
            budget: directory.object_budget(),
            pointers: &mut pointers,
        };
        let mut wire = Wire::new(bytes.as_slice(), key.offset() + u64::from(key.key_bytes()))
            .in_compressed_unit(key.compressed_extent());
        let value = T::read(&mut wire, &mut input)?;
        wire.finish()?;
        Ok(value)
    }
    fn bind<'a>(&'a self, _: &MemoryBudget, _: &EncoderRegistry) -> Result<BoundObject<'a>, Error> {
        self.validate()?;
        Ok(BoundObject::native(T::NAME, self))
    }
}

// Erase the sink only at the named-key boundary. Measuring, direct writing
// and compression can all stream an object without a second payload buffer.
pub(super) trait Output: Write + Seek {}
impl<W: Write + Seek> Output for W {}
pub(super) trait Payload {
    fn emit(&self, e: &mut Encoder<'_, &mut dyn Output>) -> io::Result<()>;
    fn declarations(&self, visit: &mut Visit<'_>) -> Result<(), Error>;
}

impl<T: Model> Payload for T {
    fn emit(&self, e: &mut Encoder<'_, &mut dyn Output>) -> io::Result<()> {
        self.write(e)
    }
    fn declarations(&self, visit: &mut Visit<'_>) -> Result<(), Error> {
        self.visit(visit)
    }
}

pub(super) fn emit<W: Write + Seek>(value: &dyn Payload, e: &mut Encoder<'_, W>) -> io::Result<()> {
    let mut sink: &mut dyn Output = e.sink;
    let mut output = Encoder {
        sink: &mut sink,
        pos: e.pos,
        base: e.base,
    };
    let result = value.emit(&mut output);
    e.pos = output.pos;
    result
}

fn invalid(message: &'static str) -> Error {
    Error::codec(ErrorKind::InvalidRequest, message)
}

fn count(len: usize) -> Result<u32, Error> {
    i32::try_from(len)
        .map(|n| n as u32)
        .map_err(|_| invalid("ROOT count exceeds signed 32-bit range"))
}

fn read_words<T: Word>(w: &mut Wire<'_>, n: usize, input: &Input) -> Result<Values<T>, Error> {
    let size = n
        .checked_mul(size_of::<T>())
        .ok_or_else(|| w.bad("ROOT array extent overflow"))?;
    let bytes = w.take(size)?;
    let mut values = BudgetArray::filled(&input.budget, n, T::default(), 0)?;
    for (slot, word) in values
        .as_mut_slice()
        .iter_mut()
        .zip(bytes.chunks_exact(size_of::<T>()))
    {
        *slot = T::decode(word);
    }
    Ok(Values::Loaded(values))
}

trait Word: Default + Copy {
    fn decode(bytes: &[u8]) -> Self;
    fn encode<W: Write + Seek>(self, e: &mut Encoder<'_, W>) -> io::Result<()>;
}
macro_rules! word {
    ($($ty:ty),+) => {$(impl Word for $ty {
        fn decode(bytes: &[u8]) -> Self { Self::from_be_bytes(bytes.try_into().expect("word width")) }
        fn encode<W:Write+Seek>(self, e:&mut Encoder<'_,W>) -> io::Result<()> { e.bytes(&self.to_be_bytes()) }
    })+};
}
word!(i8, u8, i16, u16, i32, u32, i64, f32, f64);

/// Basic ROOT object identity. Transient lifetime bits are cleared on read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TObject {
    pub unique_id: u32,
    pub status_bits: u32,
}

impl Model for TObject {
    const NAME: &'static [u8] = crate::physics::OBJECT_V1.name;
    fn read(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        let (unique_id, bits) = w.tobject_status()?;
        Ok(Self {
            unique_id,
            status_bits: bits & !super::binding::LIFETIME_BITS,
        })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.tobject(
            self.unique_id,
            self.status_bits | crate::wire::K_NOT_DELETED,
        )
    }
    fn validate(&self) -> Result<(), Error> {
        super::binding::validate_properties(super::UserInfoProperties {
            unique_id: self.unique_id,
            status_bits: self.status_bits,
        })
    }
    fn visit(&self, _: &mut Visit<'_>) -> Result<(), Error> {
        Ok(())
    }
}

/// ROOT's packed calendar value, with no time zone conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TDatime(pub u32);
impl TDatime {
    /// Year, month, day, hour, minute and second as stored by ROOT.
    pub fn components(self) -> (u16, u8, u8, u8, u8, u8) {
        let n = self.0;
        (
            1995 + (n >> 26) as u16,
            ((n >> 22) & 15) as u8,
            ((n >> 17) & 31) as u8,
            ((n >> 12) & 31) as u8,
            ((n >> 6) & 63) as u8,
            (n & 63) as u8,
        )
    }
}
impl Model for TDatime {
    const NAME: &'static [u8] = b"TDatime";
    fn read(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        Ok(Self(w.u32()?))
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.u32(self.0)
    }
    fn visit(&self, _: &mut Visit<'_>) -> Result<(), Error> {
        Ok(())
    }
}

/// A signed number of milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TTime(pub i64);

/// ROOT UUID fields in serialized byte order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TUUID(pub [u8; 16]);

impl Model for TTime {
    const NAME: &'static [u8] = b"TTime";
    fn read(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        Ok(Self(i64::from_be_bytes(super::plots::read_frame(w, 2)?)))
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        super::plots::write_frame(e, 2, &self.0.to_be_bytes())
    }
}
impl Model for TUUID {
    const NAME: &'static [u8] = b"TUUID";
    fn read(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        Ok(Self(super::plots::read_frame(w, 1)?))
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        super::plots::write_frame(e, 1, &self.0)
    }
}

/// A length-prefixed byte string. Embedded zeroes are preserved.
pub struct TString(Values<u8>);
impl TString {
    pub fn new(bytes: impl AsRef<[u8]>) -> Self {
        Self(Values::Owned(bytes.as_ref().to_vec()))
    }
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }
    pub fn as_str(&self) -> Result<&str, Error> {
        crate::strings::utf8(self.as_bytes())
    }
}
impl Model for TString {
    const NAME: &'static [u8] = b"TString";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        Ok(Self(Values::copy_from(w.string()?, &input.budget)?))
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.string(self.as_bytes())
    }
    fn validate(&self) -> Result<(), Error> {
        super::binding::validate_string(self.as_bytes(), false)
    }
    fn visit(&self, _: &mut Visit<'_>) -> Result<(), Error> {
        Ok(())
    }
}
