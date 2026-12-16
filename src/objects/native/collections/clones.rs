//! The element class is stored once per array. Unlike TObjArray, the
//! individual slots carry neither a class name nor a reference tag.
use super::*;
use crate::decoder::clones::{self, BYPASS_STREAMER};
use crate::writer::metadata::declaration;

fn element_class(name: &[u8]) -> Option<&'static Class> {
    use crate::physics::{LORENTZ_V4, VECTOR2_V3, VECTOR3_V3};
    match name {
        b"TObjString" => Some(&USER_STRING),
        b"TNamed" => declaration(name, 1),
        _ => [LORENTZ_V4, VECTOR2_V3, VECTOR3_V3]
            .into_iter()
            .find(|c| c.name == name)
            .and_then(|c| declaration(c.name, c.version)),
    }
}

// Bypass mode writes one whole column before moving to the next.
// The momentum member is itself a counted TVector3. Share the column
// order across both directions and the ordinary field codecs.
macro_rules! columns {
    ($class:expr, $column:ident) => {
        match $class {
            b"TObjString" => {
                $column!(CollectionValue::TObjString { object, .. }, *object);
                $column!(CollectionValue::TObjString { value, .. }, *value);
            }
            b"TVector3" => $column!(CollectionValue::TVector3(v), v.object, v.x, v.y, v.z),
            b"TLorentzVector" => $column!(
                CollectionValue::TLorentzVector(v),
                v.object,
                v.momentum,
                v.energy
            ),
            _ => unreachable!("validated dense clone layout"),
        }
    };
}

/// A homogeneous array with a signed ROOT index and optional empty slots.
///
/// Objectwise storage accepts `TObjString`, `TNamed`, `TVector2`, `TVector3` and
/// `TLorentzVector`. Dense memberwise arrays of `TObjString`, `TVector3` or
/// `TLorentzVector` retain their storage mode.
pub struct TClonesArray {
    object: TObject,
    name: TString,
    element: &'static Class,
    lower_bound: i32,
    slots: Values<Option<CollectionValue>>,
}

impl TClonesArray {
    /// Infer the contained class from the first occupied slot.
    pub fn new(
        name: impl AsRef<[u8]>,
        lower_bound: i32,
        values: impl IntoIterator<Item = Option<CollectionValue>>,
    ) -> Result<Self, Error> {
        let slots: Vec<_> = values.into_iter().collect();
        let element = slots
            .iter()
            .flatten()
            .next()
            .and_then(|v| element_class(v.class_name()))
            .ok_or_else(|| invalid("missing or unsupported TClonesArray element class"))?;
        let value = Self {
            object: TObject::default(),
            name: TString::new(name),
            element,
            lower_bound,
            slots: Values::Owned(slots),
        };
        value.validate()?;
        Ok(value)
    }
    pub fn name(&self) -> &[u8] {
        self.name.as_bytes()
    }
    pub fn element_class(&self) -> &'static [u8] {
        self.element.name
    }
    pub fn lower_bound(&self) -> i32 {
        self.lower_bound
    }
    pub fn len(&self) -> usize {
        self.slots.as_slice().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn slots(&self) -> &[Option<CollectionValue>] {
        self.slots.as_slice()
    }
    /// Use ROOT indices, including the array's lower bound.
    pub fn get(&self, index: i32) -> Option<&CollectionValue> {
        let pos = usize::try_from(i64::from(index) - i64::from(self.lower_bound)).ok()?;
        self.slots().get(pos)?.as_ref()
    }
    fn memberwise(&self) -> bool {
        self.object.status_bits & BYPASS_STREAMER != 0
    }
}

impl Model for TClonesArray {
    const NAME: &'static [u8] = clones::NAME;

    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut body = w.frame(clones::VERSION)?;
        let object = TObject::read(&mut body, input)?;
        let name = TString::read(&mut body, input)?;
        let selector = body.string()?;
        let (class, version) = clones::class_selector(&body, selector)?;
        let element = element_class(class)
            .filter(|c| c.version == u32::from(version))
            .ok_or_else(|| body.unsupported("TClonesArray element class or version"))?;
        let memberwise = object.status_bits & BYPASS_STREAMER != 0;
        let n = body.count()?;
        let lower_bound = body.u32()? as i32;
        let min_width = match (memberwise, class) {
            (false, _) => 1,
            (true, b"TObjString") => 11,
            (true, b"TVector3") => 34,
            (true, b"TLorentzVector") => 58,
            _ => return Err(body.unsupported("typed memberwise TClonesArray element")),
        };
        if n > body.remaining() / min_width || lower_bound.checked_add(n as i32).is_none() {
            return Err(body.bad("invalid TClonesArray extent"));
        }
        let mut slots = BudgetArray::empty_slots(&input.budget, n)?;
        if memberwise {
            for slot in slots.as_mut_slice() {
                *slot = Some(match class {
                    b"TObjString" => CollectionValue::string([]),
                    b"TVector3" => TVector3::default().into(),
                    b"TLorentzVector" => TLorentzVector::default().into(),
                    _ => unreachable!("validated dense clone layout"),
                });
            }
            macro_rules! read_column {
                ($pattern:pat, $($field:expr),+) => {{
                    $(for slot in slots.as_mut_slice() {
                        let Some($pattern) = slot else { unreachable!() };
                        $field = Field::load(&mut body, input)?;
                    })+
                }};
            }
            columns!(class, read_column);
        } else {
            for slot in slots.as_mut_slice() {
                match body.u8()? {
                    0 => continue,
                    1 => (),
                    _ => return Err(body.bad("invalid TClonesArray slot presence")),
                }
                if body.clone().frame_any()?.0 != version {
                    return Err(body.bad("TClonesArray slot version differs from selector"));
                }
                *slot = Some(CollectionValue::read(class, &mut body, input)?);
            }
        }
        body.finish()?;
        Ok(Self {
            object,
            name,
            element,
            lower_bound,
            slots: Values::Loaded(slots),
        })
    }

    fn validate(&self) -> Result<(), Error> {
        self.object.validate()?;
        self.name.validate()?;
        let len = count(self.len())?;
        if self.lower_bound.checked_add(len as i32).is_none() {
            return Err(invalid("invalid TClonesArray extent"));
        }
        for value in self.slots().iter().flatten() {
            if value.class_name() != self.element.name {
                return Err(invalid("mixed TClonesArray element classes"));
            }
            value.validate()?;
        }
        Ok(())
    }

    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        v(declaration(Self::NAME, clones::VERSION).expect("clones dictionary"))?;
        v(self.element)?;
        if self.element.name == TLorentzVector::NAME {
            v(element_class(TVector3::NAME).expect("momentum dictionary"))?;
        }
        Ok(())
    }

    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let start = e.begin_frame(clones::VERSION)?;
        self.object.write(e)?;
        self.name.write(e)?;
        let mut selector = [0; 64];
        let mut rest = &mut selector[..];
        rest.write_all(self.element.name)?;
        write!(rest, ";{}", self.element.version)?;
        let len = 64 - rest.len();
        e.string(&selector[..len])?;
        e.u32(self.len() as u32)?;
        e.u32(self.lower_bound as u32)?;
        if self.memberwise() {
            macro_rules! write_column {
                ($pattern:pat, $($field:expr),+) => {{
                    $(for slot in self.slots() {
                        let Some($pattern) = slot else { unreachable!() };
                        ($field).store(e)?;
                    })+
                }};
            }
            columns!(self.element.name, write_column);
        } else {
            for slot in self.slots() {
                e.u8(u8::from(slot.is_some()))?;
                if let Some(value) = slot {
                    value.write(e)?;
                }
            }
        }
        e.end_frame(start)
    }
}
