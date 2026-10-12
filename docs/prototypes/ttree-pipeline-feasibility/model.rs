//! THROWAWAY synthetic branch transport and deterministic scheduling model.
use crate::account::{Budget, Charge, Result, Tracked};
use std::{mem::size_of, rc::Rc};
fn count(entry: usize) -> usize {
    entry % 3 + 1
}
const N: [(usize, usize); 3] = [(0, 3), (3, 7), (7, 12)];
const X: [(usize, usize); 4] = [(0, 2), (2, 6), (6, 10), (10, 12)];
const VALUES: [(usize, usize); 3] = [(0, 4), (4, 9), (9, 12)];

struct Storage {
    x: Tracked<f64>,
    offsets: Tracked<usize>,
    values: Tracked<f64>,
    _header: Charge,
}
#[derive(Clone)]
pub struct Batch {
    storage: Rc<Storage>,
    pub start: usize,
    pub end: usize,
}
impl Batch {
    pub fn inspect(&self) {
        println!(
            "batch {}..{} x={:?} offsets={:?} child_values={:?}",
            self.start,
            self.end,
            self.storage.x.data,
            self.storage.offsets.data,
            self.storage.values.data
        );
    }
}
pub struct Reader {
    budget: Budget,
    next: usize,
}
impl Reader {
    pub fn new(budget: Budget) -> Self {
        Self { budget, next: 0 }
    }
    pub fn next_entry(&self) -> usize {
        self.next
    }
    // Input and decoded buffers coexist, simulating complete basket decode.
    fn unit(&self, branch: &str, start: usize, end: usize) -> Result<Tracked<u8>> {
        let bytes = match branch {
            "n" => (end - start) * 4,
            "x" => (end - start) * 8,
            _ => (start..end).map(count).sum::<usize>() * 8 + (end - start + 1) * 4,
        };
        let mut input = Tracked::new(&self.budget, bytes, "physical input")?;
        match branch {
            "n" => {
                for entry in start..end {
                    for byte in (count(entry) as u32).to_be_bytes() {
                        input.push(byte)?;
                    }
                }
            }
            "x" => {
                for entry in start..end {
                    for byte in (entry as f64 + 0.5).to_be_bytes() {
                        input.push(byte)?;
                    }
                }
            }
            _ => {
                let mut offset = 0u32;
                for entry in start..end {
                    for item in 0..count(entry) {
                        for byte in (entry as f64 * 100. + item as f64).to_be_bytes() {
                            input.push(byte)?;
                        }
                    }
                }
                for entry in start..end {
                    for byte in offset.to_be_bytes() {
                        input.push(byte)?;
                    }
                    offset += count(entry) as u32 * 8;
                }
                for byte in offset.to_be_bytes() {
                    input.push(byte)?;
                }
            }
        }
        let mut decoded = Tracked::new(&self.budget, bytes, "decoded whole unit")?;
        decoded.data.extend_from_slice(&input.data);
        Ok(decoded)
    }
    fn interval(&self, start: usize, end: usize) -> Result<Batch> {
        let rows = end - start;
        let mut counts = Tracked::new(&self.budget, rows, "counter dependency")?;
        for &(a, b) in &N {
            if a >= end || b <= start {
                continue;
            }
            let unit = self.unit("n", a, b)?;
            for entry in a.max(start)..b.min(end) {
                let offset = (entry - a) * 4;
                counts.push(
                    u32::from_be_bytes(unit.data[offset..offset + 4].try_into().unwrap()) as usize,
                )?;
            }
        }
        let children = counts.data.iter().sum();
        let mut x = Tracked::new(&self.budget, rows, "output x")?;
        let mut offsets = Tracked::new(&self.budget, rows + 1, "output offsets")?;
        let mut values = Tracked::new(&self.budget, children, "output child values")?;
        let header = self.budget.reserve(
            size_of::<Storage>() + 2 * size_of::<usize>(),
            "retained batch header",
        )?;
        offsets.push(0)?;
        let mut cumulative = 0;
        for n in &counts.data {
            cumulative += n;
            offsets.push(cumulative)?;
        }
        for &(a, b) in &X {
            if a >= end || b <= start {
                continue;
            }
            let unit = self.unit("x", a, b)?;
            for entry in a.max(start)..b.min(end) {
                let offset = (entry - a) * 8;
                x.push(f64::from_be_bytes(
                    unit.data[offset..offset + 8].try_into().unwrap(),
                ))?;
            }
        }
        for &(a, b) in &VALUES {
            if a >= end || b <= start {
                continue;
            }
            let unit = self.unit("values", a, b)?;
            let value_bytes = (a..b).map(count).sum::<usize>() * 8;
            for entry in a.max(start)..b.min(end) {
                let pos = value_bytes + (entry - a) * 4;
                let source_start =
                    u32::from_be_bytes(unit.data[pos..pos + 4].try_into().unwrap()) as usize;
                let source_end =
                    u32::from_be_bytes(unit.data[pos + 4..pos + 8].try_into().unwrap()) as usize;
                if (source_end - source_start) / 8 != counts.data[entry - start] {
                    return Err("counter/offset mismatch".into());
                }
                for pos in (source_start..source_end).step_by(8) {
                    values.push(f64::from_be_bytes(
                        unit.data[pos..pos + 8].try_into().unwrap(),
                    ))?;
                }
            }
        }
        Ok(Batch {
            storage: Rc::new(Storage {
                x,
                offsets,
                values,
                _header: header,
            }),
            start,
            end,
        })
    }
    pub fn try_next(&mut self, max_rows: usize) -> Result<Option<Batch>> {
        if self.next == 12 {
            return Ok(None);
        }
        let mut failure = String::new();
        for end in ((self.next + 1)..=(self.next + max_rows).min(12)).rev() {
            match self.interval(self.next, end) {
                Ok(batch) => {
                    self.next = end;
                    return Ok(Some(batch));
                }
                Err(error) if error.starts_with("pressure(") => failure = error,
                Err(error) => return Err(error),
            }
        }
        Err(failure)
    }
}
pub fn reader_walkthrough() -> Result<()> {
    println!(
        "\nSYNTHETIC reader: n/X/values baskets have unequal boundaries; n is a hidden dependency"
    );
    let budget = Budget::new(950);
    let mut reader = Reader::new(budget.clone());
    let first = reader.try_next(4)?.unwrap();
    first.inspect();
    budget.show("first retained");
    let clone = first.clone();
    budget.show("clone has no second payload charge");
    let second = reader.try_next(4)?.unwrap();
    second.inspect();
    budget.show("second retained");
    println!(
        "next with pinned output: {:?}; unpublished next={}",
        reader.try_next(4).err(),
        reader.next_entry()
    );
    drop(first);
    budget.show("dropping one clone keeps shared storage charged");
    drop(clone);
    budget.show("last owner releases first batch");
    let third = reader.try_next(4)?.unwrap();
    third.inspect();
    drop(reader);
    second.inspect();
    third.inspect();
    budget.show("batches survive reader drop");
    drop(second);
    drop(third);
    budget.show("all batch payload released");
    let budget = Budget::new(256);
    println!(
        "oversized required physical unit rejected before allocation: {:?}",
        Tracked::<u8>::new(&budget, 4096, "oversized unit").err()
    );
    budget.show("oversized unchanged budget");
    budget.set_limit(4200)?;
    let raised = Tracked::<u8>::new(&budget, 4096, "explicitly raised unit")?;
    budget.show("caller explicitly raises budget; same unit admitted");
    println!(
        "lowering below live storage refused: {:?}",
        budget.set_limit(256)
    );
    drop(raised);
    let budget = Budget::new(192);
    let mut old = Tracked::<u64>::new(&budget, 8, "old buffer")?;
    old.push(7)?;
    println!(
        "growth reserves old+new, rejects known excess: {:?}",
        old.growth_charge(16, "new growth").err()
    );
    println!("old data intact: {:?}", old.data);
    budget.show("growth rejection");
    Ok(())
}

struct ByteStorage {
    bytes: Tracked<u8>,
    _header: Charge,
}
#[derive(Clone)]
struct ByteView {
    storage: Rc<ByteStorage>,
    start: usize,
    end: usize,
}
impl ByteView {
    fn bytes(&self) -> &[u8] {
        &self.storage.bytes.data[self.start..self.end]
    }
}
pub fn sharing_walkthrough() -> Result<()> {
    println!("\nCOMPACT versus shared byte view: owning 8 bytes can pin a 256-byte unit");
    let budget = Budget::new(1000);
    let mut bytes = Tracked::new(&budget, 256, "whole pinned unit")?;
    bytes.resize(256, 7)?;
    let header = budget.reserve(
        size_of::<ByteStorage>() + 2 * size_of::<usize>(),
        "shared byte header",
    )?;
    let storage = Rc::new(ByteStorage {
        bytes,
        _header: header,
    });
    let small = ByteView {
        storage: storage.clone(),
        start: 8,
        end: 16,
    };
    drop(storage);
    budget.show("small view retains whole allocation");
    let clone = small.clone();
    budget.show("second view does not double charge");
    let mut compact = Tracked::new(&budget, 8, "compact byte copy")?;
    compact.data.extend_from_slice(small.bytes());
    budget.show("compact copy coexists with source");
    drop(small);
    budget.show("one view dropped; source still pinned");
    println!(
        "remaining view={:?}; compact={:?}",
        clone.bytes(),
        compact.data
    );
    drop(clone);
    budget.show("last view dropped; only compact copy retained");
    drop(compact);
    budget.show("all byte storage released");
    Ok(())
}

struct Job {
    id: usize,
    scratch: Charge,
    output: Charge,
}
impl Job {
    fn reserve(budget: &Budget, id: usize, scratch: usize) -> Result<Self> {
        Ok(Self {
            id,
            scratch: budget.reserve(scratch, "job scratch")?,
            output: budget.reserve(64, "job result")?,
        })
    }
    fn complete(self) -> Result<(usize, Tracked<u8>)> {
        let mut result = Tracked::from_charge(self.output, 64)?;
        result.resize(64, self.id as u8)?;
        drop(self.scratch);
        Ok((self.id, result))
    }
}
pub fn scheduler_walkthrough() -> Result<()> {
    println!("\nDETERMINISTIC scheduling model: no actual worker threads");
    let budget = Budget::new(400);
    let first = Job::reserve(&budget, 0, 128)?;
    let later = Job::reserve(&budget, 1, 64)?;
    println!(
        "third speculative job refused: {:?}",
        Job::reserve(&budget, 2, 64).err()
    );
    budget.show("earliest reservation protected");
    let later = later.complete()?;
    println!(
        "job {} completed first; publication waits for entry-order job0",
        later.0
    );
    budget.show("later result queued");
    let first = first.complete()?;
    println!("publish modeled jobs in order [{},{}]", first.0, later.0);
    budget.show("earliest completion makes progress");
    drop(first);
    drop(later);
    budget.show("ordered outputs released");
    let pending = Job::reserve(&budget, 0, 128)?;
    let completed_after_cancel = pending.complete()?;
    println!(
        "cancellation: already-running modeled job can finish; result discarded, zero new publications"
    );
    drop(completed_after_cancel);
    budget.show("cancelled work released");
    Ok(())
}
