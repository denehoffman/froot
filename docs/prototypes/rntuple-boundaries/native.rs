//! THROWAWAY recursive adapter over ROOT-exported descriptors and UNPACKED columns.
use crate::shared::{
    Case, ChildIndex, ColumnId, Columns, FieldId, GlobalEntry, LocalEntry, NodeId, Result, index,
    load_tsv, number,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
#[derive(Debug)]
struct Field {
    id: FieldId,
    parent: FieldId,
    name: String,
    source_type: String,
    role: u32,
}
#[derive(Debug)]
struct Physical {
    id: ColumnId,
    field: FieldId,
    encoding: String,
    first_element: u64,
}
struct Export {
    fields: Vec<Field>,
    columns: Vec<Physical>,
    clusters: Vec<(u64, u64, u64)>,
    lines: Vec<Vec<String>>,
}
impl Export {
    fn field(&self, id: FieldId) -> Result<&Field> {
        self.fields
            .iter()
            .find(|f| f.id == id)
            .ok_or("unknown source field".into())
    }
    fn children(&self, id: FieldId) -> Vec<FieldId> {
        self.fields
            .iter()
            .filter(|f| f.parent == id)
            .map(|f| f.id)
            .collect()
    }
    fn top(&self, name: &str) -> Result<FieldId> {
        self.fields
            .iter()
            .find(|f| f.name == name && f.parent.0 == u64::MAX - 1)
            .map(|f| f.id)
            .ok_or("literal top-level field not found".into())
    }
    fn channel(&self, tag: &str, field: FieldId, cluster: u64) -> Result<Vec<&[String]>> {
        let mut rows = Vec::new();
        for row in &self.lines {
            if row[0] == tag
                && number::<u64>(&row[1])? == field.0
                && number::<u64>(&row[2])? == cluster
            {
                rows.push(&row[3..]);
            }
        }
        rows.sort_by_key(|r| r[0].parse::<u64>().unwrap());
        for (i, row) in rows.iter().enumerate() {
            if number::<u64>(&row[0])? != i as u64 {
                return Err("exported local elements are not contiguous".into());
            }
        }
        Ok(rows)
    }
    fn build(&self, id: FieldId, cluster: u64) -> Result<Columns> {
        let field = self.field(id)?;
        let children = self.children(id);
        let columns = match field.role {
            1 => {
                let values = self.channel("SCALAR", id, cluster)?;
                match field.source_type.as_str() {
                    "double" => Columns::F64(
                        values
                            .iter()
                            .map(|r| number(&r[1]))
                            .collect::<Result<_>>()?,
                    ),
                    "std::int32_t" => Columns::I32(
                        values
                            .iter()
                            .map(|r| number(&r[1]))
                            .collect::<Result<_>>()?,
                    ),
                    _ => return Err("unadmitted prototype primitive".into()),
                }
            }
            2 => {
                if children.len() != 1 {
                    return Err("collection must have one element field".into());
                }
                let mut offsets = vec![0];
                for row in self.channel("INDEX", id, cluster)? {
                    offsets.push(index(number(&row[1])?)?);
                }
                let values = Box::new(self.build(children[0], cluster)?);
                if field.source_type.starts_with("std::optional<") {
                    let validity = offsets.windows(2).map(|p| p[1] > p[0]).collect();
                    Columns::Optional {
                        validity,
                        offsets,
                        values,
                    }
                } else {
                    Columns::Sequence { offsets, values }
                }
            }
            3 => Columns::Record(
                children
                    .into_iter()
                    .map(|child| Ok((NodeId(child.0), self.build(child, cluster)?)))
                    .collect::<Result<_>>()?,
            ),
            4 => {
                let alternatives = children
                    .into_iter()
                    .map(|child| self.build(child, cluster))
                    .collect::<Result<_>>()?;
                let mut cases = Vec::new();
                for row in self.channel("SWITCH", id, cluster)? {
                    let tag = number::<usize>(&row[1])?;
                    let child = ChildIndex(number(&row[2])?);
                    cases.push(if tag == 0 {
                        Case::Valueless
                    } else {
                        Case::Active {
                            alternative: tag - 1,
                            index: index(child.0)?,
                        }
                    });
                }
                Columns::Variant {
                    cases,
                    alternatives,
                }
            }
            _ => return Err("unknown structural role".into()),
        };
        columns.validate()?;
        Ok(columns)
    }
    fn dependencies(&self, id: FieldId, output: &mut BTreeSet<ColumnId>) {
        for c in &self.columns {
            if c.field == id {
                output.insert(c.id);
            }
        }
        for child in self.children(id) {
            self.dependencies(child, output);
        }
    }
}
fn child<'a>(record: &'a Columns, id: FieldId) -> Result<&'a Columns> {
    if let Columns::Record(v) = record {
        v.iter()
            .find(|(i, _)| i.0 == id.0)
            .map(|(_, c)| c)
            .ok_or("record missing field".into())
    } else {
        Err("not a record".into())
    }
}
fn nested_event(column: &Columns, event: usize) -> Result<Vec<Vec<f64>>> {
    if let Columns::Sequence { offsets, values } = column {
        if let Columns::Sequence {
            offsets: inner,
            values: leaf,
        } = values.as_ref()
        {
            if let Columns::F64(v) = leaf.as_ref() {
                return Ok((offsets[event]..offsets[event + 1])
                    .map(|i| v[inner[i]..inner[i + 1]].to_vec())
                    .collect());
            }
        }
    }
    Err("not a nested numeric sequence".into())
}
fn variant_value(column: &Columns, event: usize) -> Result<(Option<usize>, Option<f64>)> {
    if let Columns::Variant {
        cases,
        alternatives,
    } = column
    {
        return match cases[event] {
            Case::Valueless => Ok((None, None)),
            Case::Active { alternative, index } => {
                let value = match &alternatives[alternative] {
                    Columns::I32(v) => v[index] as f64,
                    Columns::F64(v) => v[index],
                    _ => return Err("not a prototype scalar alternative".into()),
                };
                Ok((Some(alternative), Some(value)))
            }
        };
    }
    Err("not a variant".into())
}
fn require_active_enum(column: &Columns, event: usize) -> Result<(usize, f64)> {
    match variant_value(column, event)? {
        (Some(case), Some(value)) => Ok((case, value)),
        (None, None) => Err("requested Rust enum has no valueless representation".into()),
        _ => Err("inconsistent variant conversion".into()),
    }
}
pub fn walkthrough(path: &Path) -> Result<()> {
    println!(
        "\nNATIVE adapter: descriptors and already UNPACKED ROOT column values; no Rust page/packing decoder"
    );
    let lines = load_tsv(path)?;
    let mut source = Export {
        fields: Vec::new(),
        columns: Vec::new(),
        clusters: Vec::new(),
        lines,
    };
    for row in &source.lines {
        match row[0].as_str() {
            "FIELD" => source.fields.push(Field {
                id: FieldId(number(&row[1])?),
                parent: FieldId(number(&row[2])?),
                name: row[3].clone(),
                source_type: row[4].clone(),
                role: number(&row[5])?,
            }),
            "COLUMN" => source.columns.push(Physical {
                id: ColumnId(number(&row[1])?),
                field: FieldId(number(&row[2])?),
                encoding: row[3].clone(),
                first_element: number(&row[5])?,
            }),
            "CLUSTER" => {
                source
                    .clusters
                    .push((number(&row[1])?, number(&row[2])?, number(&row[3])?))
            }
            "PAGE" if row[5] == "128" => println!(
                "format-prescribed synthesized deferred page {:?}; no disk locator/I/O",
                &row[1..]
            ),
            _ => {}
        }
    }
    for field in &source.fields {
        println!(
            "source field {:?} parent={:?} literal_name={:?} source_type={} role={}",
            field.id, field.parent, field.name, field.source_type, field.role
        );
    }
    for column in &source.columns {
        println!(
            "physical column {:?} owner={:?} encoding={} first_element={}",
            column.id, column.field, column.encoding, column.first_element
        );
    }
    let nested = source.top("nested")?;
    let maybe = source.top("maybe")?;
    let choice = source.top("choice")?;
    let late = source.top("lateChoice")?;
    let mut dependencies = BTreeSet::new();
    source.dependencies(nested, &mut dependencies);
    println!(
        "projection of literal nested field {nested:?} requires structural + leaf columns {dependencies:?}"
    );
    println!(
        "native hierarchy follows actual parent IDs; this fixture uses producer-valid names, no punctuation-derived paths"
    );
    source.clusters.sort_by_key(|(_, first, _)| *first);
    let root = FieldId(u64::MAX - 1);
    let mut all = None;
    let mut next = 0;
    for &(cluster, first, count) in &source.clusters {
        if first != next {
            return Err("cluster entry ranges are not contiguous".into());
        }
        let values = source.build(root, cluster)?;
        let projected = source.build(nested, cluster)?;
        projected.validate()?;
        println!(
            "adapter can construct nested-only logical projection: {projected:?}; exports themselves were generated by ROOT and are not an I/O pruning proof"
        );
        if values.len() != index(count)? {
            return Err("cluster top-level count mismatch".into());
        }
        println!(
            "cluster {cluster} event range [{first},{}) child offsets reset independently; columns={values:?}",
            first + count
        );
        for local in 0..count {
            let global = GlobalEntry(first + local);
            let local = LocalEntry(local);
            println!(
                "checked coordinate {:?} -> cluster {cluster} {:?}; nested={:?}",
                global,
                local,
                nested_event(child(&values, nested)?, index(local.0)?)?
            );
        }
        if let Some(existing) = &mut all {
            Columns::append(existing, values)?;
        } else {
            all = Some(values);
        }
        next += count;
    }
    let all = all.ok_or("no clusters")?;
    all.validate()?;
    // Independent high-level ROOT exports are oracles, not adapter inputs.
    let mut outer_counts: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut expected_values: BTreeMap<(usize, usize, usize), f64> = BTreeMap::new();
    for row in &source.lines {
        match row[0].as_str() {
            "OUTER" => {
                outer_counts.insert((number(&row[1])?, number(&row[2])?), number(&row[3])?);
            }
            "ELEMENT" => {
                expected_values.insert(
                    (number(&row[1])?, number(&row[2])?, number(&row[3])?),
                    number(&row[4])?,
                );
            }
            "OPTIONAL" => {
                let event = number::<usize>(&row[1])?;
                let expected = row[2] == "1";
                if let Columns::Optional {
                    validity,
                    offsets,
                    values,
                } = child(&all, maybe)?
                {
                    if validity[event] != expected {
                        return Err("optional oracle mismatch".into());
                    }
                    if expected {
                        if let Columns::I32(v) = values.as_ref() {
                            if v[offsets[event]] != number(&row[3])? {
                                return Err("optional value mismatch".into());
                            }
                        }
                    }
                }
            }
            "VARIANT" => {
                let id = source.top(&row[1])?;
                let event = number(&row[2])?;
                let actual = variant_value(child(&all, id)?, event)?;
                let expected = if row[3] == "0" {
                    (None, None)
                } else {
                    (Some(number(&row[5])?), Some(number(&row[6])?))
                };
                if actual != expected {
                    return Err(format!("variant oracle mismatch {row:?} versus {actual:?}"));
                }
            }
            "CPPVARIANT" if row[3] == "255" => println!(
                "C++ convenience observation {row:?}; source Switch tag0 drives shared Valueless, not constructor or valueless_by_exception defaults"
            ),
            _ => {}
        }
    }
    for event in 0..all.len() {
        let actual = nested_event(child(&all, nested)?, event)?;
        let expected_outer = outer_counts.keys().filter(|(e, _)| *e == event).count();
        if actual.len() != expected_outer {
            return Err("outer collection count mismatch".into());
        }
        for (outer, values) in actual.iter().enumerate() {
            if values.len() != outer_counts[&(event, outer)] {
                return Err("inner collection count mismatch".into());
            }
            for (inner, value) in values.iter().enumerate() {
                if *value != expected_values[&(event, outer, inner)] {
                    return Err("nested value oracle mismatch".into());
                }
            }
        }
    }
    for (start, end) in [(0, 2), (2, 9), (9, 12)] {
        let batch = all.slice(start, end)?;
        batch.validate()?;
        println!("public event batch {start}..{end}, independent of clusters/pages: {batch:?}");
    }
    let first = variant_value(child(&all, late)?, 0)?;
    println!(
        "actual deferred first value={first:?}; explicit typed enum with no valueless case must reject binding/conversion"
    );
    println!(
        "requested active-only enum conversion on deferred source: {:?}",
        require_active_enum(child(&all, late)?, 0)
    );
    println!(
        "requested active-only enum conversion on admitted active source: {:?}",
        require_active_enum(child(&all, choice)?, 0)?
    );
    println!(
        "NATIVE_ADAPTER_OK events={} clusters={} valueless_first_cluster=4; shared Sequence/Optional/Variant/Record shapes suffice",
        all.len(),
        source.clusters.len()
    );
    Ok(())
}
