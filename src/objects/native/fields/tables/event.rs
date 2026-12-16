//! STAR event envelope. The producer subclasses TTable for each schema.
//! A table name is accepted only within this envelope, after checking the
//! version, descriptor, column bounds and complete table extent.
use super::*;
use std::cell::Cell;

model!(StEvtHddr, 3, {
    dataset: TDataSet, run: i32, id: i32, input_trigger: u32, trigger: u32,
    energy: f32, east_a: i32, east_z: i32, west_a: i32, west_z: i32, luminosity: f32,
    east: [f32;3], west: [f32;3], impact: f32, phase: f32, generator: i32,
    bunch_crossing: [u32;2], event_id: i32, event_size: i32, event_number: i32,
    event_time: TDatime, production_time: TDatime, event_type: TString
});

struct Entry {
    class: Values<u8>,
    table: TTable,
    option: TString,
    position: usize,
    shared_with: Option<usize>,
    output_tag: Cell<u32>,
}

/// A STAR event containing a header followed by version 4 tables.
pub struct StIOEvent {
    object: TObject,
    list: TObject,
    name: TString,
    header: StEvtHddr,
    option: TString,
    entries: Values<Option<Entry>>,
}
impl StIOEvent {
    pub fn run_number(&self) -> i32 {
        self.header.run
    }
    pub fn tables(&self) -> impl Iterator<Item = &TTable> {
        self.entries.as_slice().iter().flatten().map(|e| &e.table)
    }
    pub fn table(&self, name: impl AsRef<[u8]>) -> Option<&TTable> {
        self.tables().find(|t| t.dataset.name() == name.as_ref())
    }
}
impl Model for StIOEvent {
    const NAME: &'static [u8] = b"StIOEvent";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        if w.u16()? != 1 {
            return Err(w.unsupported("STAR event version"));
        }
        let object = TObject::read(w, input)?;
        let mut body = input
            .pointers
            .next(w, &input.budget, b"TList")?
            .ok_or_else(|| w.unsupported("STAR event payload"))?;
        let mut b = body.frame(5)?;
        let list = TObject::read(&mut b, input)?;
        let name = TString::read(&mut b, input)?;
        let count = b.count()?;
        if count == 0 || count > b.remaining() / 5 {
            return Err(b.bad("STAR event size"));
        }
        let header =
            compound::load_pointer(&mut b, input)?.ok_or_else(|| b.bad("missing event header"))?;
        let option = TString::read(&mut b, input)?;
        let mut entries = BudgetArray::<Option<Entry>>::empty_slots(&input.budget, count - 1)?;
        for i in 0..count - 1 {
            let Pointer::Object { class, mut body } =
                input.pointers.pointer(&mut b, &input.budget)?
            else {
                return Err(b.unsupported("STAR table pointer"));
            };
            if class != b"TTable" && !class.starts_with(b"St_") {
                return Err(body.unsupported("STAR table class"));
            }
            let class = Values::copy_from(class, &input.budget)?;
            let position = body.at + 2;
            let mut shared_with = None;
            let table = TTable::load_with(&mut body, input, |source| {
                let defined = &entries.as_slice()[..i];
                let index = defined
                    .binary_search_by_key(&source, |e| e.as_ref().unwrap().position)
                    .ok()?;
                let descriptor = &defined[index].as_ref()?.table.descriptor;
                if descriptor.source != source {
                    return None;
                }
                shared_with = Some(index);
                Some(descriptor.clone())
            })?;
            body.finish()?;
            let option = TString::read(&mut b, input)?;
            entries.as_mut_slice()[i] = Some(Entry {
                class,
                table,
                option,
                position,
                shared_with,
                output_tag: Cell::new(0),
            });
        }
        b.finish()?;
        body.finish()?;
        Ok(Self {
            object,
            list,
            name,
            header,
            option,
            entries: Values::Loaded(entries),
        })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.u16(1)?;
        self.object.write(e)?;
        let (payload, _) = e.object(b"TList")?;
        let list = e.begin_frame(5)?;
        self.list.write(e)?;
        self.name.write(e)?;
        e.u32(self.entries.as_slice().len() as u32 + 1)?;
        let (h, _) = e.object(StEvtHddr::NAME)?;
        self.header.write(e)?;
        e.end_frame(h)?;
        self.option.write(e)?;
        for entry in self.entries.as_slice().iter().flatten() {
            let (at, _) = e.object(entry.class.as_slice())?;
            let prior = entry.shared_with.map(|i| {
                self.entries.as_slice()[i]
                    .as_ref()
                    .unwrap()
                    .output_tag
                    .get()
            });
            entry.output_tag.set(entry.table.store_with(e, prior)?);
            e.end_frame(at)?;
            entry.option.write(e)?;
        }
        e.end_frame(list)?;
        e.end_frame(payload)
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        self.header.visit(v)
    }
}
