//! THROWAWAY adapter over ROOT-exported native attribute rows, no ROOT writer.
use crate::shared::{Columns, NodeId, Result, load_tsv, number};
use std::{collections::BTreeMap, path::Path};
#[derive(Debug, Clone)]
struct Attribute {
    id: u64,
    start: u64,
    length: u64,
    code: i32,
    label: String,
}
impl Attribute {
    fn end(&self, accepted: u64) -> Result<u64> {
        let end = self
            .start
            .checked_add(self.length)
            .ok_or("attribute range overflow")?;
        if self.start > accepted || end > accepted {
            return Err("attribute range outside already accepted owner entries".into());
        }
        Ok(end)
    }
}
#[derive(Debug)]
struct Owner {
    accepted: u64,
    sets: BTreeMap<String, Vec<Attribute>>,
}
impl Owner {
    fn add(&mut self, set: &str, mut row: Attribute) -> Result<u64> {
        row.end(self.accepted)?;
        let rows = self
            .sets
            .get_mut(set)
            .ok_or("unknown owner attribute set")?;
        row.id = rows.len() as u64;
        let id = row.id;
        rows.push(row);
        Ok(id)
    }
    fn query(&self, set: &str, mode: &str, start: u64, length: u64) -> Result<Vec<u64>> {
        let end = start.checked_add(length).ok_or("query range overflow")?;
        if start > self.accepted || end > self.accepted {
            return Err("query outside owner entries".into());
        }
        let rows = self.sets.get(set).ok_or("unknown owner attribute set")?;
        let mut ids = Vec::new();
        for row in rows {
            let row_end = row.end(self.accepted)?;
            // Complete enumeration retains empties; filtered queries omit them.
            if row.length == 0 || (mode != "cover" && length == 0) {
                continue;
            }
            let selected = match mode {
                "cover" => row.start <= start && start < row_end,
                "contains" => row.start <= start && end <= row_end,
                "inside" => start <= row.start && row_end <= end,
                _ => return Err("unknown range query mode".into()),
            };
            if selected {
                ids.push(row.id);
            }
        }
        Ok(ids)
    }
}
fn ids(text: &str) -> Result<Vec<u64>> {
    if text == "-" {
        Ok(Vec::new())
    } else {
        text.split(',').map(number).collect()
    }
}
pub fn walkthrough(path: &Path) -> Result<()> {
    println!(
        "\nOWNER-INTEGRATED attributes: Rust adapts actual ROOT-exported rows, not a linked-dataset writer"
    );
    let lines = load_tsv(path)?;
    let mut owner = Owner {
        accepted: 0,
        sets: BTreeMap::new(),
    };
    for fields in &lines {
        match fields[0].as_str() {
            "OWNER" => owner.accepted = number(&fields[1])?,
            "SET" => {
                if fields[2] != "1" || fields[3] != "0" {
                    return Err("prototype admits only attribute schema1.0".into());
                }
                owner.sets.insert(fields[1].clone(), Vec::new());
            }
            "ATTR" => {
                let row = Attribute {
                    id: number(&fields[2])?,
                    start: number(&fields[3])?,
                    length: number(&fields[4])?,
                    code: number(&fields[5])?,
                    label: fields[6].clone(),
                };
                row.end(owner.accepted)?;
                let rows = owner
                    .sets
                    .get_mut(&fields[1])
                    .ok_or("row before set metadata")?;
                if row.id != rows.len() as u64 {
                    return Err("original row identity/order lost".into());
                }
                rows.push(row);
            }
            "FIELD" => println!("attribute schema descriptor {:?}", &fields[1..]),
            "KEY" => println!("ordinary directory key {:?}", &fields[1..]),
            _ => {}
        }
    }
    for (name, rows) in &owner.sets {
        let mut offsets = vec![0];
        let mut labels = Vec::new();
        for row in rows {
            labels.extend_from_slice(row.label.as_bytes());
            offsets.push(labels.len());
        }
        let user_data = Columns::Record(vec![
            (
                NodeId(3),
                Columns::I32(rows.iter().map(|r| r.code).collect()),
            ),
            (
                NodeId(4),
                Columns::Bytes {
                    offsets,
                    values: labels,
                },
            ),
        ]);
        user_data.validate()?;
        println!("set {name} decoded native user-data uses common logical columns: {user_data:?}");
        println!("owner set={name}; original-order enumeration (includes empty ranges)");
        for row in rows {
            println!(
                "  id={} range=[{},{}) length={} code={} label={}",
                row.id,
                row.start,
                row.end(owner.accepted)?,
                row.length,
                row.code,
                row.label
            );
        }
    }
    for fields in &lines {
        if fields[0] == "QUERY" {
            let start = number(&fields[3])?;
            let length = number(&fields[4])?;
            let actual = owner.query(&fields[1], &fields[2], start, length)?;
            let expected = ids(&fields[5])?;
            let mut actual_set = actual.clone();
            actual_set.sort_unstable();
            let mut expected_set = expected.clone();
            expected_set.sort_unstable();
            if actual_set != expected_set {
                return Err(format!(
                    "attribute query mismatch: {fields:?} versus {actual:?}"
                ));
            }
            println!(
                "QUERY {:?} [{start},+{length}) Rust original-order ids={actual:?}; ROOT range-sorted ids={expected:?}; same membership",
                &fields[1..3]
            );
        } else if fields[0] == "ALL" {
            println!(
                "ROOT catch-all enumeration set={} range-sorted original IDs={}; Rust preserves stored row order",
                fields[1], fields[2]
            );
        }
    }
    let name = owner
        .sets
        .keys()
        .next()
        .ok_or("no owner attribute set")?
        .clone();
    let eof = owner.accepted;
    let row = |start, length| Attribute {
        id: 0,
        start,
        length,
        code: 77,
        label: "explicit-retrospective".into(),
    };
    println!(
        "explicit writer-adapter retrospective range [1,4) admitted id={}",
        owner.add(&name, row(1, 3))?
    );
    println!(
        "explicit writer-adapter empty EOF range admitted id={}",
        owner.add(&name, row(eof, 0))?
    );
    for (start, length) in [(eof + 1, 0), (eof - 1, 2), (u64::MAX, 1)] {
        let before = owner.sets[&name].len();
        let result = owner.add(&name, row(start, length));
        println!(
            "range [{start},+{length}) result={result:?} accepted-row count before={before} after={}",
            owner.sets[&name].len()
        );
        if result.is_ok() || owner.sets[&name].len() != before {
            return Err("range rejection mutated accepted attributes".into());
        }
    }
    println!(
        "ATTRIBUTE_ADAPTER_OK owner_entries={eof}; original ranges never clipped/coalesced; explicit ranges are modeled writer admission, not ROOT output"
    );
    Ok(())
}
