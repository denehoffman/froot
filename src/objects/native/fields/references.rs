//! Persistent process identifiers are file-local. Reading a reference
//! exposes its stored identifier without resolving or loading the target.
use super::*;

model!(TProcessID, 1, { named: Name });
impl TProcessID {
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    pub fn guid(&self) -> &[u8] {
        self.named.title.as_slice()
    }
}

model!(TProcessUUID, 1, {
    pub process: TProcessID, uuids: Object<THashList>, active: Object<TBits>
});
impl TProcessUUID {
    pub fn uuids(&self) -> Option<&THashList> {
        self.uuids.0.as_ref()
    }
    pub fn active(&self) -> Option<&TBits> {
        self.active.0.as_ref()
    }
}

model!(TRefTable, 3, {
    pub object: TObject, pub size: i32,
    parents: Object<TObjArray>, owner: Part, guids: Strings,
});
impl TRefTable {
    pub fn parents(&self) -> Option<&TObjArray> {
        self.parents.0.as_ref()
    }
    pub fn owner(&self) -> Option<&CollectionValue> {
        self.owner.0.as_ref()
    }
    pub fn process_guids(&self) -> impl Iterator<Item = &[u8]> {
        self.guids.names()
    }
}

/// ROOT object identity plus a file-local process index or UUID.
pub struct TRef {
    object: TObject,
    process: Process,
}

enum Process {
    Index(u16),
    Uuid(TString),
}

impl TRef {
    pub fn unique_id(&self) -> u32 {
        self.object.unique_id
    }
    pub fn process_index(&self) -> Option<u16> {
        match self.process {
            Process::Index(n) => Some(n),
            _ => None,
        }
    }
    pub fn uuid(&self) -> Option<&[u8]> {
        match &self.process {
            Process::Uuid(s) => Some(s.as_bytes()),
            _ => None,
        }
    }
}
impl Model for TRef {
    const NAME: &'static [u8] = b"TRef";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let object = TObject::read(w, input)?;
        let process = if object.status_bits & (1 << 5) != 0 {
            Process::Uuid(TString::read(w, input)?)
        } else {
            Process::Index(w.u16()?)
        };
        Ok(Self { object, process })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        self.object.write(e)?;
        match &self.process {
            Process::Index(n) => e.u16(*n),
            Process::Uuid(s) => s.write(e),
        }
    }
    fn visit(&self, _: &mut Visit<'_>) -> Result<(), Error> {
        Ok(())
    }
}

/// A sequence of persistent object IDs that share one process index.
/// When copying, preserve the corresponding `ProcessIDN` key and its targets.
pub struct TRefArray {
    pub object: TObject,
    pub name: TString,
    pub lower_bound: i32,
    pub process_index: u16,
    ids: Values<u32>,
}
impl TRefArray {
    pub fn ids(&self) -> &[u32] {
        self.ids.as_slice()
    }
}
impl Model for TRefArray {
    const NAME: &'static [u8] = b"TRefArray";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(1)?;
        let object = TObject::read(&mut b, input)?;
        let name = TString::read(&mut b, input)?;
        let n = b.count()?;
        let lower_bound = b.u32()? as i32;
        let process_index = b.u16()?;
        let ids = read_words(&mut b, n, input)?;
        b.finish()?;
        Ok(Self {
            object,
            name,
            lower_bound,
            process_index,
            ids,
        })
    }
    fn validate(&self) -> Result<(), Error> {
        self.object.validate()?;
        self.name.validate()
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let at = e.begin_frame(1)?;
        self.object.write(e)?;
        self.name.write(e)?;
        e.u32(self.ids().len() as u32)?;
        self.lower_bound.encode(e)?;
        e.u16(self.process_index)?;
        for &id in self.ids() {
            e.u32(id)?;
        }
        e.end_frame(at)
    }
    fn visit(&self, _: &mut Visit<'_>) -> Result<(), Error> {
        Ok(())
    }
}
