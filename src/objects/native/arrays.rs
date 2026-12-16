use super::*;

macro_rules! arrays {
    ($($class:ident => $ty:ty),+ $(,)?) => {$(
        #[doc=concat!("ROOT `",stringify!($class),"` with native `",stringify!($ty),"` elements.")]
        pub struct $class(Values<$ty>);
        impl $class {
            pub fn new(values: impl Into<Vec<$ty>>) -> Self {
                Self(Values::Owned(values.into()))
            }
            pub fn as_slice(&self) -> &[$ty] { self.0.as_slice() }
            pub fn as_mut_slice(&mut self) -> &mut [$ty] { self.0.as_mut_slice() }
        }
        impl AsRef<[$ty]> for $class {
            fn as_ref(&self) -> &[$ty] { self.as_slice() }
        }
        impl Model for $class {
            const NAME: &'static [u8] = stringify!($class).as_bytes();
            fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
                let n = w.count()?;
                Ok(Self(read_words(w, n, input)?))
            }
            fn validate(&self) -> Result<(), Error> {
                count(self.as_slice().len()).map(drop)
            }
            fn visit(&self, _: &mut Visit<'_>) -> Result<(), Error> { Ok(()) }
            fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
                e.u32(self.as_slice().len() as u32)?;
                for &x in self.as_slice() { x.encode(e)?; }
                Ok(())
            }
        }
    )+}
}
arrays!(
    TArrayC => i8, TArrayS => i16, TArrayI => i32, TArrayL => i64,
    TArrayL64 => i64, TArrayF => f32, TArrayD => f64
);

/// Packed ROOT bits, numbered from the low bit in each byte.
pub struct TBits {
    pub object: TObject,
    len: u32,
    bytes: Values<u8>,
}
impl TBits {
    pub fn new(bits: u32) -> Self {
        Self {
            object: TObject::default(),
            len: bits,
            bytes: Values::Owned(vec![0; bits.div_ceil(8) as usize]),
        }
    }
    pub fn len(&self) -> usize {
        self.len as usize
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn get(&self, index: usize) -> Option<bool> {
        (index < self.len()).then(|| self.bytes.as_slice()[index / 8] & (1 << (index % 8)) != 0)
    }
    pub fn set(&mut self, index: usize, value: bool) -> Result<(), Error> {
        if index >= self.len() {
            return Err(invalid("TBits index out of range"));
        }
        let byte = &mut self.bytes.as_mut_slice()[index / 8];
        let mask = 1 << (index % 8);
        *byte = (*byte & !mask) | if value { mask } else { 0 };
        Ok(())
    }
}
impl Model for TBits {
    const NAME: &'static [u8] = b"TBits";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(1)?;
        let object = TObject::read(&mut b, input)?;
        let len = b.u32()?;
        let bytes = b.count()?;
        if bytes < len.div_ceil(8) as usize {
            return Err(b.bad("TBits capacity smaller than bit count"));
        }
        presence(&mut b, bytes)?;
        let bytes = Values::copy_from(b.take(bytes)?, &input.budget)?;
        b.finish()?;
        Ok(Self { object, len, bytes })
    }
    fn validate(&self) -> Result<(), Error> {
        self.object.validate()
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let frame = e.begin_frame(1)?;
        self.object.write(e)?;
        e.u32(self.len)?;
        let bytes = self.bytes.as_slice();
        e.u32(bytes.len() as u32)?;
        e.u8(u8::from(!bytes.is_empty()))?;
        e.bytes(bytes)?;
        e.end_frame(frame)
    }
}

pub(super) fn presence(w: &mut Wire<'_>, len: usize) -> Result<(), Error> {
    match w.u8()? {
        1 => Ok(()),
        0 if len == 0 => Ok(()),
        _ => Err(w.bad("invalid ROOT array presence flag")),
    }
}
