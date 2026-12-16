//! A field sequence defines both directions of a counted class. A change
//! in field order requires a separate layout.
use super::*;
use crate::objects::plots::Name;

pub(super) trait Field: Sized {
    const NEEDS_CATALOG: bool = false;
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error>;
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()>;
    fn check(&self) -> Result<(), Error> {
        Ok(())
    }
    fn dictionaries(&self, _: &mut Visit<'_>) -> Result<(), Error> {
        Ok(())
    }
}
impl<T: Model> Field for T {
    const NEEDS_CATALOG: bool = T::NEEDS_CATALOG;
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        Self::read(w, input)
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        self.write(e)
    }
    fn check(&self) -> Result<(), Error> {
        self.validate()
    }
    fn dictionaries(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        self.visit(v)
    }
}
macro_rules! scalar {
    ($($ty:ty),+) => {$(impl Field for $ty {
        fn load(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
            Ok(Self::decode(w.take(size_of::<Self>())?))
        }
        fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
            self.encode(e)
        }
    })+};
}
scalar!(u8, i16, i32, i64, u32, f32, f64);
impl Field for bool {
    fn load(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        match w.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(w.bad("invalid boolean")),
        }
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.u8(u8::from(*self))
    }
}
impl Field for Name {
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        Self::read(w, &input.budget)
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        self.write(e)
    }
    fn check(&self) -> Result<(), Error> {
        crate::objects::binding::validate_string(self.name.as_slice(), true)?;
        crate::objects::binding::validate_string(self.title.as_slice(), false)
    }
}

macro_rules! model {
    (@declare $visit:ident, $version:literal, custom) => {};
    (@declare $visit:ident, $version:literal,) => {
        let class = crate::writer::metadata::declaration(Self::NAME, $version)
            .unwrap_or_else(|| dictionary(Self::NAME));
        $visit(class)?;
    };
    ($(#[$attr:meta])* $class:ident, $version:literal $(| $old:literal)* $([$mode:ident])?, {
        $($vis:vis $name:ident: $field:ty),* $(,)?
    }) => {
        $(#[$attr])*
        #[doc = concat!("ROOT `", stringify!($class), "`. Writes version ", stringify!($version), ".")]
        pub struct $class { $($vis $name: $field),* }

        impl Model for $class {
            const NEEDS_CATALOG: bool = false $(|| <$field as Field>::NEEDS_CATALOG)*;
            const NAME: &'static [u8] = stringify!($class).as_bytes();

            fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
                let (version, mut frame) = w.frame_any()?;
                if ![$version, $($old),*].contains(&version) {
                    return Err(frame.unsupported(concat!(stringify!($class), " version")));
                }
                let value = Self {
                    $($name: <$field as Field>::load(&mut frame, input)?),*
                };
                frame.finish()?;
                Ok(value)
            }

            fn validate(&self) -> Result<(), Error> {
                $(self.$name.check()?;)*
                Ok(())
            }

            fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
                model!(@declare v, $version, $($mode)?);
                $(self.$name.dictionaries(v)?;)*
                Ok(())
            }

            fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
                let frame = e.begin_frame($version)?;
                $(self.$name.store(e)?;)*
                e.end_frame(frame)
            }
        }
    };
}

macro_rules! empty_class {
    ($name:ident,$version:literal) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct $name;
        impl Model for $name {
            const NAME: &'static [u8] = stringify!($name).as_bytes();
            fn read(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
                w.frame($version)?.finish()?;
                Ok(Self)
            }
            fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
                crate::objects::plots::write_frame(e, $version, &[])
            }
        }
    };
}
use crate::wire::Pointer;

fn vector<'a>(w: &mut Wire<'a>, min_size: usize) -> Result<(Wire<'a>, usize), Error> {
    let (version, mut body) = w.frame_any()?;
    if !matches!(version, 9 | 10) {
        return Err(body.unsupported("STL vector layout"));
    }
    let n = body.count()?;
    if n > body.remaining() / min_size {
        return Err(body.bad("STL vector extent"));
    }
    Ok((body, n))
}

struct Numbers<T>(Values<T>);
impl<T: Word> Field for Numbers<T> {
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let (mut b, n) = vector(w, size_of::<T>())?;
        let values = read_words(&mut b, n, input)?;
        b.finish()?;
        Ok(Self(values))
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let at = e.begin_frame(10)?;
        e.u32(self.0.as_slice().len() as u32)?;
        for x in self.0.as_slice() {
            x.encode(e)?;
        }
        e.end_frame(at)
    }
}

struct Strings(Values<Option<TString>>);
impl Strings {
    fn names(&self) -> impl Iterator<Item = &[u8]> {
        self.0.as_slice().iter().flatten().map(TString::as_bytes)
    }
}
impl Field for Strings {
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let (mut b, n) = vector(w, 1)?;
        let mut data = BudgetArray::empty_slots(&input.budget, n)?;
        for slot in data.as_mut_slice() {
            *slot = Some(TString::read(&mut b, input)?);
        }
        b.finish()?;
        Ok(Self(Values::Loaded(data)))
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let at = e.begin_frame(10)?;
        e.u32(self.0.as_slice().len() as u32)?;
        for name in self.names() {
            e.string(name)?;
        }
        e.end_frame(at)
    }
}

struct Object<T>(Option<T>);
impl<T: Model> Field for Object<T> {
    const NEEDS_CATALOG: bool = T::NEEDS_CATALOG;
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        compound::load_pointer(w, input).map(Self)
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        compound::pointer(&self.0, e)
    }
    fn check(&self) -> Result<(), Error> {
        self.0.as_ref().map_or(Ok(()), Model::validate)
    }
    fn dictionaries(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        if let Some(value) = &self.0 {
            value.visit(v)?;
        }
        Ok(())
    }
}

// TObject* and TF1AbsComposition* carry the concrete class at runtime.
struct Part(Option<CollectionValue>);
impl Field for Part {
    const NEEDS_CATALOG: bool = true;
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        match input.pointers.pointer(w, &input.budget)? {
            Pointer::Null => Ok(Self(None)),
            Pointer::Object { class, mut body } => {
                let value = input.nested(&mut body, |w, i| CollectionValue::read(class, w, i))?;
                body.finish()?;
                Ok(Self(Some(value)))
            }
            Pointer::Reference(_) => Err(w.unsupported("shared object pointer")),
        }
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        if let Some(value) = &self.0 {
            let (at, _) = e.object(value.class_name())?;
            value.write(e)?;
            e.end_frame(at)
        } else {
            e.u32(0)
        }
    }
    fn dictionaries(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        if let Some(value) = &self.0 {
            value.visit(v)?;
        }
        Ok(())
    }
}

struct Parts(Values<Option<Part>>);
impl Field for Parts {
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let (mut b, n) = vector(w, 4)?;
        let mut data = BudgetArray::empty_slots(&input.budget, n)?;
        for slot in data.as_mut_slice() {
            *slot = Some(Part::load(&mut b, input)?);
        }
        b.finish()?;
        Ok(Self(Values::Loaded(data)))
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let at = e.begin_frame(10)?;
        e.u32(self.0.as_slice().len() as u32)?;
        for obj in self.0.as_slice().iter().flatten() {
            obj.store(e)?;
        }
        e.end_frame(at)
    }
    fn dictionaries(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        for obj in self.0.as_slice().iter().flatten() {
            obj.dictionaries(v)?;
        }
        Ok(())
    }
}

impl<T: Word, const N: usize> Field for [T; N] {
    fn load(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        let mut values = [T::default(); N];
        for value in &mut values {
            *value = T::decode(w.take(size_of::<T>())?);
        }
        Ok(values)
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        for value in self {
            value.encode(e)?;
        }
        Ok(())
    }
}

mod polygon;
pub use polygon::{TH2Poly, TH2PolyBin};
mod styles;
pub use styles::*;
mod tree;
pub use tree::{TBranchRef, TChain, TChainElement};
mod tables;
pub use tables::{StIOEvent, TDataSet, TTable, TTableColumn, TTableDescriptor};
mod roofit;
pub use roofit::{RooArgList, RooFitResult, RooRealVar, RooUniformBinning};
mod drawing;
pub use drawing::*;
mod references;
pub use references::*;
mod functions;
pub use functions::*;
