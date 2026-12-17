//! Stored chain manifests and reference branches. The TTree and TBranch
//! bases here hold metadata only. Event baskets belong to the dataset reader.
use super::*;

struct Features;
impl Field for Features {
    fn load(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        if !w.io_features()?.1 {
            return Err(w.unsupported("chain I/O features"));
        }
        Ok(Self)
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.features()
    }
    fn dictionaries(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        v(crate::writer::metadata::declaration(b"ROOT::TIOFeatures", 1).expect("tree features"))
    }
}

struct ClusterRanges {
    limits: [i64; 6],
    ends: Values<i64>,
    sizes: Values<i64>,
}
impl Field for ClusterRanges {
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let n = w.count()?;
        let limits = <[i64; 6]>::load(w, input)?;
        arrays::presence(w, n)?;
        let ends = read_words(w, n, input)?;
        arrays::presence(w, n)?;
        let sizes = read_words(w, n, input)?;
        Ok(Self {
            limits,
            ends,
            sizes,
        })
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.u32(self.ends.as_slice().len() as u32)?;
        self.limits.store(e)?;
        for column in [&self.ends, &self.sizes] {
            e.u8(u8::from(!column.as_slice().is_empty()))?;
            for value in column.as_slice() {
                value.encode(e)?;
            }
        }
        Ok(())
    }
}

model!(TTree, 20, {
    named: Name, line: TAttLine, fill: TAttFill, marker: TAttMarker,
    entries: i64, total: i64, compressed: i64, saved: i64, flushed: i64, weight: f64,
    timer: i32, scan: i32, update: i32, offset_len: i32, clusters: ClusterRanges,
    features: Features, branches: TObjArray, leaves: TObjArray,
    aliases: Object<TList>, values: TArrayD, indices: TArrayI, index: Object<TTreeIndex>,
    friends: Object<TList>, user_info: Object<TList>, references: Object<TBranchRef>
});

// A normal reference branch with disk baskets cannot be transplanted as
// an independent key. Accept an empty basket directory with absent arrays.
struct NoBaskets;
impl Field for NoBaskets {
    fn load(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        if w.take(3)? != [0, 0, 0] {
            return Err(w.unsupported("reference branch basket offsets"));
        }
        Ok(Self)
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.bytes(&[0, 0, 0])
    }
}
model!(TBranch, 13, {
    named: Name, fill: TAttFill, compression: i32, basket_size: i32, offset_len: i32,
    baskets_written: i32, entry_number: i64, features: Features, offset: i32, capacity: i32,
    split: i32, entries: i64, first: i64, total: i64, compressed: i64,
    branches: TObjArray, leaves: TObjArray, baskets: TObjArray, offsets: NoBaskets, filename: TString
});

model!(TBranchRef, 1, { branch: TBranch, table: Object<TRefTable> });
impl TBranchRef {
    pub fn name(&self) -> &[u8] {
        self.branch.named.name.as_slice()
    }
    pub fn table(&self) -> Option<&TRefTable> {
        self.table.0.as_ref()
    }
}

model!(TChainElement, 2 [custom], {
    named: Name, pub entries: i64, pub packets: i32, pub packet_size: i32, pub status: i32
});
impl TChainElement {
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.named.title.as_slice()
    }
}

struct ChainMembers {
    offsets: Values<i64>,
    trees: usize,
    files: TObjArray,
    status: TList,
}
impl Field for ChainMembers {
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let n = w.count()?;
        let trees = w.count()?;
        if trees >= n && trees != 0 {
            return Err(w.bad("TChain offset count"));
        }
        arrays::presence(w, n)?;
        let offsets = read_words(w, n, input)?;
        let files = TObjArray::read(w, input)?;
        let status = TList::read(w, input)?;
        if files.len() != trees
            || files.lower_bound() != 0
            || (0..trees)
                .any(|i| !matches!(files.get(i as i32), Some(CollectionValue::TChainElement(_))))
        {
            return Err(w.unsupported("TChain file inventory"));
        }
        Ok(Self {
            offsets,
            trees,
            files,
            status,
        })
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let offsets = self.offsets.as_slice();
        e.u32(offsets.len() as u32)?;
        e.u32(self.trees as u32)?;
        e.u8(u8::from(!offsets.is_empty()))?;
        for (i, offset) in offsets.iter().enumerate() {
            // The unused capacity of a ROOT offset array can contain stale bytes.
            e.u64(if i <= self.trees { *offset as u64 } else { 0 })?;
        }
        self.files.write(e)?;
        self.status.write(e)
    }
    fn dictionaries(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        self.files.visit(v)?;
        self.status.visit(v)
    }
}

model!(TChain, 5, { tree: TTree, members: ChainMembers });
impl TChain {
    pub fn name(&self) -> &[u8] {
        self.tree.named.name.as_slice()
    }
    /// Serialized manifest entries. No file named here is opened.
    pub fn files(&self) -> impl Iterator<Item = &TChainElement> {
        (0..self.members.trees).filter_map(|i| match self.members.files.get(i as i32) {
            Some(CollectionValue::TChainElement(element)) => Some(element),
            _ => None,
        })
    }
    /// The first entry in each tree followed by the terminal offset, when stored.
    pub fn offsets(&self) -> &[i64] {
        let offsets = self.members.offsets.as_slice();
        &offsets[..offsets.len().min(self.members.trees + 1)]
    }
    pub fn branch_status(&self) -> &TList {
        &self.members.status
    }
}
