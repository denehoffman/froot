//! TH2Poly partitions the display area into cells. Several cell lists can
//! point to the same bin in the final list. Serialize them in a single pass.
use super::*;
use crate::objects::histogram::PolygonHeader;

model!(TH2PolyBin, 1, {
    pub object: TObject, pub changed: bool, pub number: i32, polygon: Part,
    pub area: f64, pub content: f64, pub xmin: f64, pub ymin: f64, pub xmax: f64, pub ymax: f64
});
impl TH2PolyBin {
    pub fn polygon(&self) -> Option<&CollectionValue> {
        self.polygon.0.as_ref()
    }
}

/// Polygon bins, display partitions and nine flow counters from a ROOT TH2Poly v3.
pub struct TH2Poly {
    header: PolygonHeader,
    overflow: [f64; 9],
    partition: [u32; 2],
    cells: Values<Option<TList>>,
    step: [f64; 2],
    empty: Values<u8>,
    inside: Values<u8>,
    floating: bool,
    bins: Option<TList>,
}

impl TH2Poly {
    pub fn name(&self) -> &[u8] {
        self.header.name()
    }
    pub fn title(&self) -> &[u8] {
        self.header.title()
    }
    pub fn overflow(&self) -> &[f64; 9] {
        &self.overflow
    }
    pub fn partition(&self) -> [u32; 2] {
        self.partition
    }
    pub fn bins(&self) -> impl Iterator<Item = &TH2PolyBin> {
        self.bins
            .iter()
            .flat_map(TList::entries)
            .filter_map(|(obj, _)| match obj {
                Some(CollectionValue::TH2PolyBin(bin)) => Some(&**bin),
                _ => None,
            })
    }

    fn cells(&self) -> impl Iterator<Item = &TList> {
        self.cells.as_slice().iter().flatten()
    }
    fn together<T>(&self, f: impl FnOnce() -> T) -> T {
        match self
            .bins
            .as_ref()
            .into_iter()
            .chain(self.cells())
            .find(|list| !list.is_empty())
        {
            Some(list) => list.together(f),
            None => f(),
        }
    }
}

impl Model for TH2Poly {
    const NAME: &'static [u8] = b"TH2Poly";
    const NEEDS_CATALOG: bool = true;
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(3)?;
        let header = PolygonHeader::read(&mut b, &input.budget, input.pointers)?;
        let overflow = <[f64; 9]>::load(&mut b, input)?;
        let partition = [b.u32()?, b.u32()?];
        let n = b.count()?;
        let mut loop_frame = b.frame(10)?;
        if partition[0].checked_mul(partition[1]) != Some(n as u32)
            || n > loop_frame.remaining() / 21
        {
            return Err(loop_frame.bad("polygon partition size"));
        }
        let mut cells = BudgetArray::empty_slots(&input.budget, n)?;
        for cell in cells.as_mut_slice() {
            *cell = Some(TList::read(&mut loop_frame, input)?);
        }
        loop_frame.finish()?;
        let step = <[f64; 2]>::load(&mut b, input)?;
        let mut flags = || {
            arrays::presence(&mut b, n)?;
            let bytes = b.take(n)?;
            if bytes.iter().any(|&flag| flag > 1) {
                return Err(b.bad("polygon partition flag"));
            }
            Values::copy_from(bytes, &input.budget)
        };
        let empty = flags()?;
        let inside = flags()?;
        let floating = bool::load(&mut b, input)?;
        let bins = compound::load_pointer::<TList>(&mut b, input)?;
        b.finish()?;
        let count = bins.as_ref().map_or(0, TList::len);
        if count + overflow.len() != header.cells {
            return Err(w.bad("polygon bin count"));
        }
        for list in cells.as_slice().iter().flatten().chain(bins.iter()) {
            for (value, _) in list.entries() {
                if !matches!(value,Some(CollectionValue::TH2PolyBin(bin)) if bin.number>0 && bin.number as usize<=count)
                {
                    return Err(w.bad("invalid polygon bin"));
                }
            }
        }
        Ok(Self {
            header,
            overflow,
            partition,
            cells: Values::Loaded(cells),
            step,
            empty,
            inside,
            floating,
            bins,
        })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        self.together(|| {
            let start = e.begin_frame(3)?;
            self.header.write(e)?;
            self.overflow.store(e)?;
            self.partition.store(e)?;
            let n = self.cells.as_slice().len();
            e.u32(n as u32)?;
            let frame = e.begin_frame(10)?;
            for cell in self.cells() {
                cell.write(e)?;
            }
            e.end_frame(frame)?;
            self.step.store(e)?;
            for flags in [&self.empty, &self.inside] {
                e.u8(u8::from(n > 0))?;
                e.bytes(flags.as_slice())?;
            }
            self.floating.store(e)?;
            compound::pointer(&self.bins, e)?;
            e.end_frame(start)
        })
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        self.together(|| {
            self.header.declarations(dictionary(Self::NAME), v)?;
            for list in self.cells().chain(self.bins.iter()) {
                list.visit(v)?;
            }
            Ok(())
        })
    }
}
