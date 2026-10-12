//! THROWAWAY bounded codecs for this exact current-class producer profile.
use crate::shared::{
    ByteOffset, Columns, NodeId, Result, bounded_interval, index, load_tsv, number,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}
impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }
    fn take(&mut self, length: usize) -> Result<&'a [u8]> {
        let end = self
            .position
            .checked_add(length)
            .ok_or("class body offset overflow")?;
        let bytes = self
            .bytes
            .get(self.position..end)
            .ok_or("truncated bounded class body")?;
        self.position = end;
        Ok(bytes)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn bytestring(&mut self) -> Result<&'a [u8]> {
        let short = self.u8()?;
        let length = if short == 255 {
            self.u32()? as usize
        } else {
            short as usize
        };
        self.take(length)
    }
    fn frame(&mut self, version: u16) -> Result<Cursor<'a>> {
        let count = self.u32()?;
        if count & 0x40000000 == 0 {
            return Err("expected direct class-body byte count, not outer object/class tag".into());
        }
        let bytes = self.take((count & 0x3fffffff) as usize)?;
        let mut body = Cursor::new(bytes);
        let actual = body.u16()?;
        if actual != version {
            return Err(format!(
                "unadmitted class body version {actual}, expected {version}"
            ));
        }
        Ok(body)
    }
    fn end(&self) -> Result<()> {
        if self.position != self.bytes.len() {
            Err("unconsumed bytes in bounded class body".into())
        } else {
            Ok(())
        }
    }
}
#[derive(Debug)]
struct Base {
    unique: u32,
    bits: u32,
}
fn object(cursor: &mut Cursor<'_>) -> Result<Base> {
    if cursor.u16()? != 1 {
        return Err("unadmitted TObject profile".into());
    }
    let base = Base {
        unique: cursor.u32()?,
        bits: cursor.u32()?,
    };
    if base.bits != 0 {
        return Err("probe admits only this fixture's unreferenced TObject bits".into());
    }
    Ok(base)
}
#[derive(Debug)]
struct Vector {
    base: Base,
    xyz: [f64; 3],
}
fn vector(cursor: &mut Cursor<'_>) -> Result<Vector> {
    let mut body = cursor.frame(3)?;
    let base = object(&mut body)?;
    let xyz = [body.f64()?, body.f64()?, body.f64()?];
    body.end()?;
    Ok(Vector { base, xyz })
}
#[derive(Debug)]
struct Lorentz {
    base: Base,
    p: Vector,
    e: f64,
}
fn lorentz(cursor: &mut Cursor<'_>) -> Result<Lorentz> {
    let mut body = cursor.frame(4)?;
    let base = object(&mut body)?;
    let p = vector(&mut body)?;
    let e = body.f64()?;
    body.end()?;
    Ok(Lorentz { base, p, e })
}
// Codec-declared logical node IDs, separate from RNTuple source/physical IDs.
fn node(id: u64) -> NodeId {
    NodeId(1_000_000 + id)
}
fn base_columns(base: &Base) -> Columns {
    Columns::Record(vec![
        (node(1), Columns::U32(vec![base.unique])),
        (node(2), Columns::U32(vec![base.bits])),
    ])
}
fn vector_columns(v: &Vector) -> Columns {
    Columns::Record(vec![
        (node(10), base_columns(&v.base)),
        (node(11), Columns::F64(vec![v.xyz[0]])),
        (node(12), Columns::F64(vec![v.xyz[1]])),
        (node(13), Columns::F64(vec![v.xyz[2]])),
    ])
}
fn lorentz_columns(v: &Lorentz) -> Columns {
    Columns::Record(vec![
        (node(20), base_columns(&v.base)),
        (node(21), vector_columns(&v.p)),
        (node(22), Columns::F64(vec![v.e])),
    ])
}
struct Decoded {
    columns: Columns,
    numeric: Vec<f64>,
    slots: Option<(usize, Vec<usize>)>,
}
trait BodyCodec {
    fn class(&self) -> &'static str;
    fn version(&self) -> u16;
    fn decode(&self, body: &[u8]) -> Result<Decoded>;
}
struct VectorCodec;
impl BodyCodec for VectorCodec {
    fn class(&self) -> &'static str {
        "TVector3"
    }
    fn version(&self) -> u16 {
        3
    }
    fn decode(&self, bytes: &[u8]) -> Result<Decoded> {
        let mut cursor = Cursor::new(bytes);
        let v = vector(&mut cursor)?;
        cursor.end()?;
        Ok(Decoded {
            columns: vector_columns(&v),
            numeric: v.xyz.to_vec(),
            slots: None,
        })
    }
}
struct LorentzCodec;
impl BodyCodec for LorentzCodec {
    fn class(&self) -> &'static str {
        "TLorentzVector"
    }
    fn version(&self) -> u16 {
        4
    }
    fn decode(&self, bytes: &[u8]) -> Result<Decoded> {
        let mut cursor = Cursor::new(bytes);
        let v = lorentz(&mut cursor)?;
        cursor.end()?;
        let mut numeric = v.p.xyz.to_vec();
        numeric.push(v.e);
        Ok(Decoded {
            columns: lorentz_columns(&v),
            numeric,
            slots: None,
        })
    }
}
struct ClonesCodec;
impl BodyCodec for ClonesCodec {
    fn class(&self) -> &'static str {
        "TClonesArray"
    }
    fn version(&self) -> u16 {
        4
    }
    fn decode(&self, bytes: &[u8]) -> Result<Decoded> {
        let mut cursor = Cursor::new(bytes);
        let mut body = cursor.frame(4)?;
        let base = object(&mut body)?;
        let name = body.bytestring()?;
        let element = body.bytestring()?;
        if element != b"TLorentzVector;4" {
            return Err("unadmitted clone element class/version".into());
        }
        let extent = body.u32()?;
        if extent > 64 {
            return Err("unadmitted prototype clone extent".into());
        }
        let lower_bound = body.u32()? as i32;
        let mut present = Vec::new();
        let mut validity = Vec::new();
        let mut offsets = vec![0];
        let mut values: Option<Columns> = None;
        for slot in 0..extent as usize {
            match body.u8()? {
                0 => validity.push(false),
                1 => {
                    validity.push(true);
                    present.push(slot);
                    let v = lorentz(&mut body)?;
                    let columns = lorentz_columns(&v);
                    if let Some(values) = &mut values {
                        values.append(columns)?;
                    } else {
                        values = Some(columns);
                    }
                }
                _ => return Err("invalid objectwise clone presence marker".into()),
            }
            offsets.push(present.len());
        }
        body.end()?;
        cursor.end()?;
        let values = values.ok_or("this clone fixture has present slots")?;
        let slots = Columns::Sequence {
            offsets: vec![0, extent as usize],
            values: Box::new(Columns::Optional {
                validity,
                offsets,
                values: Box::new(values),
            }),
        };
        let columns = Columns::Record(vec![
            (node(30), base_columns(&base)),
            (node(31), Columns::I32(vec![lower_bound])),
            (node(32), slots),
            (
                node(33),
                Columns::Bytes {
                    offsets: vec![0, name.len()],
                    values: name.to_vec(),
                },
            ),
        ]);
        println!(
            "  codec clone companion name={:?} element={:?} lower_bound={lower_bound} extent={extent}; name bytes and holes retained",
            String::from_utf8_lossy(name),
            String::from_utf8_lossy(element)
        );
        Ok(Decoded {
            columns,
            numeric: Vec::new(),
            slots: Some((extent as usize, present)),
        })
    }
}
pub fn walkthrough(directory: &Path) -> Result<()> {
    println!(
        "\nSTREAM adapter: actual exported stored byte intervals; fresh bounded codecs, not a Rust page/envelope engine"
    );
    let lines = load_tsv(&directory.join("stream.tsv"))?;
    let bytes = fs::read(directory.join("stream-payloads.bin")).map_err(|e| e.to_string())?;
    let vector_codec = VectorCodec;
    let lorentz_codec = LorentzCodec;
    let clones_codec = ClonesCodec;
    let codecs: [&dyn BodyCodec; 3] = [&vector_codec, &lorentz_codec, &clones_codec];
    let mut declarations: BTreeMap<String, (String, u16, u32)> = BTreeMap::new();
    let mut values = BTreeMap::new();
    let mut clones = BTreeMap::new();
    let mut first_payload: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut contexts = BTreeSet::new();
    let mut outputs: BTreeMap<String, Columns> = BTreeMap::new();
    let mut intervals = 0;
    for row in &lines {
        match row[0].as_str() {
            "SOURCEFIELD" | "COLUMN" | "CLUSTER" => println!("descriptor {row:?}"),
            "FIELD" => {
                declarations.insert(
                    row[1].clone(),
                    (row[2].clone(), number(&row[3])?, number(&row[4])?),
                );
            }
            "VALUE" => {
                values.insert(
                    (row[1].clone(), number::<u64>(&row[2])?),
                    row[3..]
                        .iter()
                        .map(|s| number::<f64>(s))
                        .collect::<Result<Vec<_>>>()?,
                );
            }
            "CLONES" => {
                clones.insert(
                    (row[1].clone(), number::<u64>(&row[2])?),
                    (
                        number::<usize>(&row[3])?,
                        row[4]
                            .split(',')
                            .map(number::<usize>)
                            .collect::<Result<Vec<_>>>()?,
                    ),
                );
            }
            "INFO" => println!(
                "encountered nested metadata class={} version={} checksum={}",
                row[1], row[2], row[3]
            ),
            "EXTRA" => {
                let raw = fs::read(directory.join(&row[1])).map_err(|e| e.to_string())?;
                if raw.len() != number::<usize>(&row[5])? {
                    return Err("extra metadata extraction length mismatch".into());
                }
                println!(
                    "actual extra-type-info serialized TList {} bytes; ROOT supplies parsed INFO, Rust does not decode TList here",
                    raw.len()
                );
            }
            _ => {}
        }
    }
    for row in &lines {
        if row[0] != "INTERVAL" {
            continue;
        }
        let field = &row[1];
        let event = number::<u64>(&row[2])?;
        let cluster = number::<u64>(&row[3])?;
        let start = number::<u64>(&row[4])?;
        let end = number::<u64>(&row[5])?;
        let offset = ByteOffset(number(&row[6])?);
        let length = number::<u64>(&row[7])?;
        let context = number::<u64>(&row[8])?;
        if end.checked_sub(start) != Some(length) || !contexts.insert(context) {
            return Err("interval coordinate/context inconsistency".into());
        }
        let payload = bounded_interval(&bytes, offset, length)?;
        let (class, version, checksum) = declarations
            .get(field)
            .ok_or("interval missing field declaration")?;
        let codec = codecs
            .iter()
            .find(|c| c.class() == class && c.version() == *version)
            .ok_or("unregistered class/version")?;
        let decoded = codec.decode(payload)?;
        decoded.columns.validate()?;
        if let Some(expected) = values.get(&(field.clone(), event)) {
            if &decoded.numeric != expected {
                return Err("decoded physics object values disagree with ROOT".into());
            }
        }
        if let Some(expected) = clones.get(&(field.clone(), event)) {
            if decoded.slots.as_ref() != Some(expected) {
                return Err("objectwise clone extent/holes disagree with ROOT".into());
            }
        }
        if let Some(first) = first_payload.get(field) {
            if first.as_slice() != payload {
                return Err("repeated-value fixture changed context-dependent bytes".into());
            }
        } else {
            first_payload.insert(field.clone(), payload.to_vec());
        }
        let fragments: Vec<_> = lines
            .iter()
            .filter(|r| r[0] == "PAGE_PART" && r[1] == *field && r[2] == row[2])
            .collect();
        let mut next = start;
        for fragment in &fragments {
            if number::<u64>(&fragment[4])? != next {
                return Err("page fragments do not partition value interval".into());
            }
            next = number(&fragment[5])?;
        }
        if next != end {
            return Err("missing final page fragment".into());
        }
        println!(
            "fresh context={context} field={field} event={event} cluster={cluster} local_byte_interval=[{start},{end}) export_offset={} length={length} pages={} class={class} version={version} checksum={checksum} numeric={:?} slots={:?}",
            offset.0,
            fragments.len(),
            decoded.numeric,
            decoded.slots
        );
        if let Some(existing) = outputs.get_mut(field) {
            existing.append(decoded.columns)?;
        } else {
            outputs.insert(field.clone(), decoded.columns);
        }
        intervals += 1;
    }
    for (name, columns) in &outputs {
        columns.validate()?;
        println!("decoded {name} common logical columns: {columns:?}");
    }
    let first = first_payload["p4"].as_slice();
    println!(
        "truncated TLV rejected: {:?}",
        lorentz_codec.decode(&first[..first.len() - 1]).err()
    );
    println!(
        "overflowing exported interval rejected: {:?}",
        bounded_interval(&bytes, ByteOffset(u64::MAX), 2).err()
    );
    println!(
        "native projection plans select dependency columns; a streamed member request still requires its bounded complete class body and parsing; actual projected file I/O is not implemented here"
    );
    println!(
        "STREAM_ADAPTER_OK intervals={intervals} source_fields=4 physical_columns=8 fresh_contexts={}; TLV/TVector and admitted objectwise clones decoded by Rust from actual stored intervals",
        contexts.len()
    );
    let _ = index(0)?;
    Ok(())
}
