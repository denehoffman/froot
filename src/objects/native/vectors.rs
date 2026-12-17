use super::*;
use crate::physics::{LORENTZ_V4, VECTOR2_V3, VECTOR3_V3};

fn declaration(class: crate::physics::ClassVersion) -> &'static Class {
    crate::writer::metadata::declaration(class.name, class.version).expect("physics dictionary")
}

// The v2 stream dropped the TObject base. v3 restored it.
macro_rules! vector {
    ($name:ident, $class:ident, $($axis:ident),+) => {
        #[doc = concat!("ROOT `", stringify!($name), "`. Reads v1 through v3 and writes v3.")]
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct $name {
            pub object: TObject,
            $(pub $axis: f64),+
        }
        impl $name {
            pub fn new($($axis: f64),+) -> Self {
                Self { object: TObject::default(), $($axis),+ }
            }
        }
        impl Model for $name {
            const NAME: &'static [u8] = $class.name;
            fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
                let (version, mut b) = w.frame_any()?;
                let object = match version {
                    1 | 3 => TObject::read(&mut b, input)?,
                    2 => TObject::default(),
                    _ => return Err(b.unsupported("unknown vector class version")),
                };
                let result = Self { object, $($axis: f64::from_bits(b.u64()?)),+ };
                b.finish()?;
                Ok(result)
            }
            fn validate(&self) -> Result<(), Error> {
                self.object.validate()
            }
            fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
                let start = e.begin_frame($class.version)?;
                self.object.write(e)?;
                $(e.u64(self.$axis.to_bits())?;)+
                e.end_frame(start)
            }
            fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
                v(declaration($class))
            }
        }
    };
}
vector!(TVector2, VECTOR2_V3, x, y);
vector!(TVector3, VECTOR3_V3, x, y, z);

/// A ROOT v4 four-vector containing a streamed `TVector3` and energy.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TLorentzVector {
    pub object: TObject,
    pub momentum: TVector3,
    pub energy: f64,
}
impl TLorentzVector {
    pub fn new(px: f64, py: f64, pz: f64, energy: f64) -> Self {
        Self {
            object: TObject::default(),
            momentum: TVector3::new(px, py, pz),
            energy,
        }
    }
}
impl Model for TLorentzVector {
    const NAME: &'static [u8] = LORENTZ_V4.name;
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(LORENTZ_V4.version)?;
        let object = TObject::read(&mut b, input)?;
        let momentum = TVector3::read(&mut b, input)?;
        let energy = f64::from_bits(b.u64()?);
        b.finish()?;
        Ok(Self {
            object,
            momentum,
            energy,
        })
    }
    fn validate(&self) -> Result<(), Error> {
        self.object.validate()?;
        self.momentum.validate()
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let start = e.begin_frame(LORENTZ_V4.version)?;
        self.object.write(e)?;
        self.momentum.write(e)?;
        e.u64(self.energy.to_bits())?;
        e.end_frame(start)
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        v(declaration(LORENTZ_V4))?;
        self.momentum.visit(v)
    }
}
