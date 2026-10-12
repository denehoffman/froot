//! THROWAWAY x/D,y/I raw-basket writer with pinned, fixed-capacity schema replay.
//! It patches annotated ROOT-produced metadata, not a general TTree serializer.
use crate::account::{Budget, Charge, Result, Tracked};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};
#[derive(Clone, Copy)]
struct Site {
    offset: usize,
    width: usize,
    count: usize,
}
struct Manifest {
    text: Tracked<u8>,
}
impl Manifest {
    fn load(path: &Path, budget: &Budget) -> Result<Self> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let len = usize::try_from(file.metadata().map_err(|e| e.to_string())?.len())
            .map_err(|e| e.to_string())?;
        let mut text = Tracked::new(budget, len, "annotated manifest")?;
        text.resize(len, 0)?;
        file.read_exact(&mut text.data).map_err(|e| e.to_string())?;
        std::str::from_utf8(&text.data).map_err(|e| e.to_string())?;
        Ok(Self { text })
    }
    fn site(&self, name: &str) -> Result<Site> {
        for line in std::str::from_utf8(&self.text.data).unwrap().lines() {
            let mut fields = line.split_whitespace();
            if fields.next() != Some(name) {
                continue;
            }
            let mut next = || {
                fields
                    .next()
                    .ok_or("manifest field missing".into())
                    .and_then(|x| x.parse::<usize>().map_err(|e| e.to_string()))
            };
            return Ok(Site {
                offset: next()?,
                width: next()?,
                count: next()?,
            });
        }
        Err(format!("manifest missing {name}"))
    }
    fn branch_site(&self, branch: usize, field: usize) -> Result<Site> {
        // Static names avoid heap strings while performing normal metadata lookup.
        const NAMES: [[&str; 8]; 2] = [
            [
                "x.fWriteBasket",
                "x.fEntryNumber",
                "x.fEntries",
                "x.fTotBytes",
                "x.fZipBytes",
                "x.fBasketBytes",
                "x.fBasketEntry",
                "x.fBasketSeek",
            ],
            [
                "y.fWriteBasket",
                "y.fEntryNumber",
                "y.fEntries",
                "y.fTotBytes",
                "y.fZipBytes",
                "y.fBasketBytes",
                "y.fBasketEntry",
                "y.fBasketSeek",
            ],
        ];
        self.site(NAMES[branch][field])
    }
}
#[derive(Clone, Copy)]
struct Index {
    bytes: u32,
    first: u64,
    seek: u64,
}
struct Branch {
    name: &'static str,
    width: usize,
    target: usize,
    pending: Tracked<u8>,
    indexes: Tracked<Index>,
    first: u64,
    total: u64,
}
pub struct Writer {
    budget: Budget,
    manifest: Manifest,
    source: File,
    output: File,
    tree: Site,
    finish_reservation: Option<Charge>,
    header: Tracked<u8>,
    branches: [Branch; 2],
    pub entries: u64,
    failed: bool,
}
impl Writer {
    pub fn new(
        source_path: &Path,
        manifest_path: &Path,
        output_path: &Path,
        budget: Budget,
    ) -> Result<Self> {
        let manifest = Manifest::load(manifest_path, &budget)?;
        let tree = manifest.site("tree.key")?;
        let finish_reservation = budget.reserve(tree.count, "fixed tree finish image")?;
        let mut source = File::open(source_path).map_err(|e| e.to_string())?;
        let header = Tracked::new(&budget, 70, "basket header")?;
        // Validate the narrow annotation/profile instead of accepting arbitrary ROOT templates.
        for (name, expected) in [
            ("file.version", 64004),
            ("file.BEGIN", 100),
            ("file.units", 4),
            ("file.compress", 0),
            ("tree.class_version", 20),
            ("x.class_version", 13),
            ("y.class_version", 13),
            ("x.fMaxBaskets", 128),
            ("y.fMaxBaskets", 128),
        ] {
            let site = manifest.site(name)?;
            let mut bytes = [0u8; 8];
            source
                .seek(SeekFrom::Start(site.offset as u64))
                .map_err(|e| e.to_string())?;
            source
                .read_exact(&mut bytes[8 - site.width..])
                .map_err(|e| e.to_string())?;
            if u64::from_be_bytes(bytes) != expected {
                return Err(format!("profile guard failed: {name}"));
            }
        }
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .open(output_path)
            .map_err(|e| e.to_string())?;
        let mut copy = Tracked::new(&budget, 512, "bootstrap copy buffer")?;
        copy.resize(512, 0)?;
        source.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        loop {
            let len = source.read(&mut copy.data).map_err(|e| e.to_string())?;
            if len == 0 {
                break;
            }
            output
                .write_all(&copy.data[..len])
                .map_err(|e| e.to_string())?;
        }
        drop(copy);
        let branches = [
            Branch {
                name: "x",
                width: 8,
                target: 4,
                pending: Tracked::new(&budget, 0, "x initial")?,
                indexes: Tracked::new(&budget, 0, "x indexes")?,
                first: 0,
                total: 0,
            },
            Branch {
                name: "y",
                width: 4,
                target: 5,
                pending: Tracked::new(&budget, 0, "y initial")?,
                indexes: Tracked::new(&budget, 0, "y indexes")?,
                first: 0,
                total: 0,
            },
        ];
        Ok(Self {
            budget,
            manifest,
            source,
            output,
            tree,
            finish_reservation: Some(finish_reservation),
            header,
            branches,
            entries: 0,
            failed: false,
        })
    }
    pub fn initial_peak(&self) -> usize {
        self.budget.peak()
    }
    pub fn append(&mut self) -> Result<()> {
        if self.failed {
            return Err("writer Failed".into());
        }
        // Preflight all known allocations BEFORE event mutation/emission. Partial
        // final baskets already own an admitted index slot when their first row enters.
        let mut pending = [None, None];
        let mut indexes = [None, None];
        for i in 0..2 {
            let branch = &self.branches[i];
            if branch.indexes.data.len() + 1 >= 128 {
                return Err("fixed profile basket limit".into());
            }
            pending[i] = branch.pending.growth_charge(
                branch.pending.data.len() + branch.width,
                "branch payload growth",
            )?;
            indexes[i] = branch
                .indexes
                .growth_charge(branch.indexes.data.len() + 1, "basket index growth")?;
        }
        for i in 0..2 {
            if let Err(error) = self.branches[i]
                .pending
                .grow(pending[i].take())
                .and_then(|_| self.branches[i].indexes.grow(indexes[i].take()))
            {
                self.failed = true;
                return Err(error);
            }
        }
        let result = (|| {
            for byte in (self.entries as f64 + 0.5).to_be_bytes() {
                self.branches[0].pending.push(byte)?;
            }
            for byte in (self.entries as i32 + 10).to_be_bytes() {
                self.branches[1].pending.push(byte)?;
            }
            self.entries += 1;
            for i in 0..2 {
                if self.branches[i].pending.data.len()
                    == self.branches[i].target * self.branches[i].width
                {
                    self.flush(i)?;
                }
            }
            Ok(())
        })();
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn flush(&mut self, i: usize) -> Result<()> {
        let branch = &self.branches[i];
        if branch.pending.data.is_empty() {
            return Ok(());
        }
        let seek = self.output.stream_position().map_err(|e| e.to_string())?;
        let size = 70 + branch.pending.data.len();
        let rows = branch.pending.data.len() / branch.width;
        self.header.data.clear();
        // TKey v1004 uses wide seeks; TBasket v3 fixed-size primitive leaves have no offset tail.
        for bytes in [
            &(size as u32).to_be_bytes()[..],
            &1004_u16.to_be_bytes(),
            &(branch.pending.data.len() as u32).to_be_bytes(),
            &0_u32.to_be_bytes(),
            &70_u16.to_be_bytes(),
            &0_u16.to_be_bytes(),
            &seek.to_be_bytes(),
            &100_u64.to_be_bytes(),
        ] {
            for byte in bytes {
                self.header.push(*byte)?;
            }
        }
        for text in ["TBasket", branch.name, "events"] {
            self.header.push(text.len() as u8)?;
            for byte in text.as_bytes() {
                self.header.push(*byte)?;
            }
        }
        for bytes in [
            &3_u16.to_be_bytes()[..],
            &32000_u32.to_be_bytes(),
            &(branch.width as u32).to_be_bytes(),
            &(rows as u32).to_be_bytes(),
            &(size as u32).to_be_bytes(),
            &[0u8],
        ] {
            for byte in bytes {
                self.header.push(*byte)?;
            }
        }
        if self.header.data.len() != 70 {
            return Err("basket header length".into());
        }
        self.output
            .write_all(&self.header.data)
            .map_err(|e| e.to_string())?;
        self.output
            .write_all(&branch.pending.data)
            .map_err(|e| e.to_string())?;
        let branch = &mut self.branches[i];
        branch.indexes.push(Index {
            bytes: size as u32,
            first: branch.first,
            seek,
        })?;
        branch.first += rows as u64;
        branch.total += size as u64;
        branch.pending.data.clear();
        Ok(())
    }
    fn put(image: &mut [u8], base: usize, site: Site, index: usize, value: u64) -> Result<()> {
        if index >= site.count {
            return Err("patch count".into());
        }
        let offset = site
            .offset
            .checked_sub(base)
            .and_then(|x| x.checked_add(index * site.width))
            .ok_or("patch arithmetic")?;
        let bytes = value.to_be_bytes();
        image
            .get_mut(offset..offset + site.width)
            .ok_or("patch bounds")?
            .copy_from_slice(&bytes[8 - site.width..]);
        Ok(())
    }
    pub fn finish(mut self) -> Result<(u64, usize)> {
        if self.failed {
            return Err("writer Failed; finish cannot repair".into());
        }
        self.flush(0)?;
        self.flush(1)?;
        let eof = self.output.stream_position().map_err(|e| e.to_string())?;
        let mut image =
            Tracked::from_charge(self.finish_reservation.take().unwrap(), self.tree.count)?;
        image.resize(self.tree.count, 0)?;
        self.source
            .seek(SeekFrom::Start(self.tree.offset as u64))
            .map_err(|e| e.to_string())?;
        self.source
            .read_exact(&mut image.data)
            .map_err(|e| e.to_string())?;
        let total = self.branches.iter().map(|b| b.total).sum();
        for name in [
            "tree.fEntries",
            "tree.fTotBytes",
            "tree.fZipBytes",
            "tree.fSavedBytes",
        ] {
            let value = if name == "tree.fEntries" {
                self.entries
            } else {
                total
            };
            Self::put(
                &mut image.data,
                self.tree.offset,
                self.manifest.site(name)?,
                0,
                value,
            )?;
        }
        for (branch_id, branch) in self.branches.iter().enumerate() {
            for (field, value) in [
                branch.indexes.data.len() as u64,
                self.entries,
                self.entries,
                branch.total,
                branch.total,
            ]
            .into_iter()
            .enumerate()
            {
                let site = self.manifest.branch_site(branch_id, field)?;
                Self::put(&mut image.data, self.tree.offset, site, 0, value)?;
            }
            for field in 5..8 {
                let site = self.manifest.branch_site(branch_id, field)?;
                if site.count != 128 {
                    return Err("profile index capacity".into());
                }
                for index in 0..128 {
                    Self::put(&mut image.data, self.tree.offset, site, index, 0)?;
                }
                for (index, entry) in branch.indexes.data.iter().enumerate() {
                    let value = match field {
                        5 => entry.bytes as u64,
                        6 => entry.first,
                        _ => entry.seek,
                    };
                    Self::put(&mut image.data, self.tree.offset, site, index, value)?;
                }
                if field == 6 {
                    Self::put(
                        &mut image.data,
                        self.tree.offset,
                        site,
                        branch.indexes.data.len(),
                        self.entries,
                    )?;
                }
            }
        }
        self.budget
            .show("finish image replaces its reservation; indexes coexist");
        self.output
            .seek(SeekFrom::Start(self.tree.offset as u64))
            .map_err(|e| e.to_string())?;
        self.output
            .write_all(&image.data)
            .map_err(|e| e.to_string())?;
        for name in ["file.END", "free.tailFirst"] {
            let site = self.manifest.site(name)?;
            if site.width != 4 || eof > i32::MAX as u64 {
                return Err("small-file profile limit".into());
            }
            self.output
                .seek(SeekFrom::Start(site.offset as u64))
                .map_err(|e| e.to_string())?;
            self.output
                .write_all(&(eof as u32).to_be_bytes())
                .map_err(|e| e.to_string())?;
        }
        self.output.flush().map_err(|e| e.to_string())?;
        println!(
            "RUST_FINISH entries={} x_baskets={} y_baskets={} bytes={eof} accounted_peak={} limit={} [fixed schema replay, not generic metadata serialization]",
            self.entries,
            self.branches[0].indexes.data.len(),
            self.branches[1].indexes.data.len(),
            self.budget.peak(),
            self.budget.limit()
        );
        Ok((self.entries, self.budget.peak()))
    }
    pub fn fail_after_mutation(&mut self) -> Result<()> {
        if self.failed {
            return Err("writer Failed".into());
        }
        self.output
            .write_all(b"INJECTED_PARTIAL")
            .map_err(|e| e.to_string())?;
        self.failed = true;
        Err("injected after output mutation".into())
    }
}

pub fn walkthrough(source: &Path, manifest: &Path, directory: &Path) -> Result<()> {
    println!(
        "\nACTUAL narrow Rust wire writer: fresh x/D,y/I baskets and in-place fixed metadata replay"
    );
    let budget = Budget::new(20_000);
    let mut writer = Writer::new(
        source,
        manifest,
        &directory.join("PROTOTYPE-fits.root"),
        budget.clone(),
    )?;
    let initial_peak = writer.initial_peak();
    budget.show("writer opened; finish workspace reserved");
    for _ in 0..61 {
        writer.append()?;
    }
    writer.finish()?;
    budget.show("writer dropped all accounted allocations");
    let tight = Budget::new(initial_peak + 128);
    let mut writer = Writer::new(
        source,
        manifest,
        &directory.join("PROTOTYPE-prefix.root"),
        tight.clone(),
    )?;
    loop {
        let before = writer.entries;
        match writer.append() {
            Ok(()) if writer.entries < 61 => {}
            Ok(()) => return Err("tight growth scenario did not reject".into()),
            Err(error) => {
                println!(
                    "KNOWN_GROWTH_REJECT before={before} after={} error={error}; remains Open, can finish accepted prefix",
                    writer.entries
                );
                break;
            }
        }
    }
    let (entries, _) = writer.finish()?;
    println!("prefix_accepted={entries}");
    tight.show("tight writer released");
    let budget = Budget::new(20_000);
    let mut writer = Writer::new(
        source,
        manifest,
        &directory.join("PROTOTYPE-failed.root"),
        budget.clone(),
    )?;
    writer.append()?;
    println!("late mutation error: {:?}", writer.fail_after_mutation());
    println!("further append: {:?}", writer.append());
    println!("failed terminal finish: {:?}", writer.finish());
    budget.show("failed writer released");
    Ok(())
}
