//! Index keys use the same custom streamer as indexes attached to a tree.
use super::*;
use crate::objects::plots::{Name, Pointers};

/// Stored lookup order of a ROOT tree. Reading an index does not reorder rows.
/// Version 1 has a single packed value per row. Version 2 stores two columns.
pub struct TTreeIndex {
    named: Name,
    major_name: TString,
    minor_name: TString,
    major: Values<i64>,
    minor: Option<Values<i64>>,
    entries: Values<i64>,
}

impl TTreeIndex {
    pub fn major_name(&self) -> &[u8] {
        self.major_name.as_bytes()
    }
    pub fn minor_name(&self) -> &[u8] {
        self.minor_name.as_bytes()
    }
    pub fn major_values(&self) -> &[i64] {
        self.major.as_slice()
    }
    pub fn minor_values(&self) -> Option<&[i64]> {
        self.minor.as_ref().map(Values::as_slice)
    }
    pub fn entry_numbers(&self) -> &[i64] {
        self.entries.as_slice()
    }

    pub(crate) fn embedded(mut w: Wire<'_>, budget: MemoryBudget) -> Result<Self, Error> {
        let mut pointers = Pointers::new(0);
        let index = Self::read(
            &mut w,
            &mut Input {
                budget,
                pointers: &mut pointers,
            },
        )?;
        w.finish()?;
        Ok(index)
    }
}
impl Model for TTreeIndex {
    const NAME: &'static [u8] = b"TTreeIndex";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let (version, mut b) = w.frame_any()?;
        if !matches!(version, 1 | 2) {
            return Err(b.unsupported("TTreeIndex version"));
        }
        let mut base = b.frame(1)?;
        let named = Name::read(&mut base, &input.budget)?;
        base.finish()?;
        let major_name = TString::read(&mut b, input)?;
        let minor_name = TString::read(&mut b, input)?;
        let n = usize::try_from(b.entries()?)
            .map_err(|_| b.bad("TTreeIndex count exceeds address space"))?;
        if n.checked_mul(if version == 1 { 16 } else { 24 }) != Some(b.remaining()) {
            return Err(b.bad("TTreeIndex extent"));
        }
        let major = read_words(&mut b, n, input)?;
        let minor = (version == 2)
            .then(|| read_words(&mut b, n, input))
            .transpose()?;
        let entries = read_words(&mut b, n, input)?;
        b.finish()?;
        Ok(Self {
            named,
            major_name,
            minor_name,
            major,
            minor,
            entries,
        })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let start = e.begin_frame(if self.minor.is_some() { 2 } else { 1 })?;
        let base = e.begin_frame(1)?;
        self.named.write(e)?;
        e.end_frame(base)?;
        self.major_name.write(e)?;
        self.minor_name.write(e)?;
        e.u64(self.entry_numbers().len() as u64)?;
        for column in [
            self.major_values(),
            self.minor_values().unwrap_or_default(),
            self.entry_numbers(),
        ] {
            for value in column {
                value.encode(e)?;
            }
        }
        e.end_frame(start)
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        v(dictionary(b"TVirtualIndex"))
    }
}
