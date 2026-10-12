//! THROWAWAY structural columns and checked coordinate carriers, not a library API.
use std::{fs, path::Path};
pub type Result<T> = std::result::Result<T, String>;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FieldId(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ColumnId(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeId(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalEntry(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalEntry(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChildIndex(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteOffset(pub u64);
#[derive(Debug, Clone, PartialEq)]
pub enum Case {
    Valueless,
    Active { alternative: usize, index: usize },
}
#[derive(Debug)]
pub enum Columns {
    I32(Vec<i32>),
    U32(Vec<u32>),
    F64(Vec<f64>),
    Bytes {
        offsets: Vec<usize>,
        values: Vec<u8>,
    },
    Record(Vec<(NodeId, Columns)>),
    Sequence {
        offsets: Vec<usize>,
        values: Box<Columns>,
    },
    Optional {
        validity: Vec<bool>,
        offsets: Vec<usize>,
        values: Box<Columns>,
    },
    Variant {
        cases: Vec<Case>,
        alternatives: Vec<Columns>,
    },
}
impl Columns {
    pub fn append(&mut self, other: Self) -> Result<()> {
        match (self, other) {
            (Self::I32(a), Self::I32(b)) => a.extend(b),
            (Self::U32(a), Self::U32(b)) => a.extend(b),
            (Self::F64(a), Self::F64(b)) => a.extend(b),
            (
                Self::Bytes {
                    offsets: a,
                    values: av,
                },
                Self::Bytes {
                    offsets: b,
                    values: bv,
                },
            ) => {
                let base = av.len();
                a.extend(b.into_iter().skip(1).map(|x| x + base));
                av.extend(bv);
            }
            (Self::Record(a), Self::Record(b)) => {
                if a.len() != b.len() {
                    return Err("record schemas differ".into());
                }
                for ((aid, ac), (bid, bc)) in a.iter_mut().zip(b) {
                    if *aid != bid {
                        return Err("source field identity changed".into());
                    }
                    ac.append(bc)?;
                }
            }
            (
                Self::Sequence {
                    offsets: a,
                    values: av,
                },
                Self::Sequence {
                    offsets: b,
                    values: bv,
                },
            ) => {
                let base = av.len();
                a.extend(b.into_iter().skip(1).map(|x| x + base));
                av.append(*bv)?;
            }
            (
                Self::Optional {
                    validity: a,
                    offsets: ao,
                    values: av,
                },
                Self::Optional {
                    validity: b,
                    offsets: bo,
                    values: bv,
                },
            ) => {
                let base = av.len();
                a.extend(b);
                ao.extend(bo.into_iter().skip(1).map(|x| x + base));
                av.append(*bv)?;
            }
            (
                Self::Variant {
                    cases: a,
                    alternatives: av,
                },
                Self::Variant {
                    cases: b,
                    alternatives: bv,
                },
            ) => {
                if av.len() != bv.len() {
                    return Err("variant declarations differ".into());
                }
                a.extend(b.into_iter().map(|case| match case {
                    Case::Valueless => Case::Valueless,
                    Case::Active { alternative, index } => Case::Active {
                        alternative,
                        index: index + av[alternative].len(),
                    },
                }));
                for (a, b) in av.iter_mut().zip(bv) {
                    a.append(b)?;
                }
            }
            _ => return Err("logical shapes differ".into()),
        }
        Ok(())
    }
    pub fn slice(&self, start: usize, end: usize) -> Result<Self> {
        if start > end || end > self.len() {
            return Err("batch range outside logical columns".into());
        }
        Ok(match self {
            Self::I32(v) => Self::I32(v[start..end].to_vec()),
            Self::U32(v) => Self::U32(v[start..end].to_vec()),
            Self::F64(v) => Self::F64(v[start..end].to_vec()),
            Self::Bytes { offsets, values } => {
                let a = offsets[start];
                let b = offsets[end];
                Self::Bytes {
                    offsets: offsets[start..=end].iter().map(|n| n - a).collect(),
                    values: values[a..b].to_vec(),
                }
            }
            Self::Record(v) => Self::Record(
                v.iter()
                    .map(|(id, c)| Ok((*id, c.slice(start, end)?)))
                    .collect::<Result<_>>()?,
            ),
            Self::Sequence { offsets, values } => {
                let a = offsets[start];
                let b = offsets[end];
                Self::Sequence {
                    offsets: offsets[start..=end].iter().map(|n| n - a).collect(),
                    values: Box::new(values.slice(a, b)?),
                }
            }
            Self::Optional {
                validity,
                offsets,
                values,
            } => {
                let a = offsets[start];
                let b = offsets[end];
                Self::Optional {
                    validity: validity[start..end].to_vec(),
                    offsets: offsets[start..=end].iter().map(|n| n - a).collect(),
                    values: Box::new(values.slice(a, b)?),
                }
            }
            Self::Variant {
                cases,
                alternatives,
            } => {
                let mut output = alternatives
                    .iter()
                    .map(|c| c.slice(0, 0))
                    .collect::<Result<Vec<_>>>()?;
                let mut selected = Vec::new();
                for case in &cases[start..end] {
                    selected.push(match case {
                        Case::Valueless => Case::Valueless,
                        Case::Active { alternative, index } => {
                            let target = &mut output[*alternative];
                            let destination = target.len();
                            target.append(alternatives[*alternative].slice(*index, *index + 1)?)?;
                            Case::Active {
                                alternative: *alternative,
                                index: destination,
                            }
                        }
                    });
                }
                Self::Variant {
                    cases: selected,
                    alternatives: output,
                }
            }
        })
    }
    pub fn len(&self) -> usize {
        match self {
            Self::I32(v) => v.len(),
            Self::U32(v) => v.len(),
            Self::F64(v) => v.len(),
            Self::Record(v) => v.first().map_or(0, |(_, c)| c.len()),
            Self::Bytes { offsets, .. } => offsets.len() - 1,
            Self::Sequence { offsets, .. } => offsets.len() - 1,
            Self::Optional { validity, .. } => validity.len(),
            Self::Variant { cases, .. } => cases.len(),
        }
    }
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::I32(_) | Self::U32(_) | Self::F64(_) => {}
            Self::Bytes { offsets, values } => check_offsets(offsets, values.len())?,
            Self::Record(fields) => {
                for (_, child) in fields {
                    child.validate()?;
                    if child.len() != self.len() {
                        return Err("record column length mismatch".into());
                    }
                }
            }
            Self::Sequence { offsets, values } => {
                values.validate()?;
                check_offsets(offsets, values.len())?;
            }
            Self::Optional {
                validity,
                offsets,
                values,
            } => {
                values.validate()?;
                check_offsets(offsets, values.len())?;
                if offsets.len() != validity.len() + 1 {
                    return Err("optional length mismatch".into());
                }
                for (i, present) in validity.iter().enumerate() {
                    if offsets[i + 1] - offsets[i] != usize::from(*present) {
                        return Err("optional must consume zero or one child".into());
                    }
                }
            }
            Self::Variant {
                cases,
                alternatives,
            } => {
                for child in alternatives {
                    child.validate()?;
                }
                for case in cases {
                    if let Case::Active { alternative, index } = case {
                        let child = alternatives
                            .get(*alternative)
                            .ok_or("variant case outside declared alternatives")?;
                        if *index >= child.len() {
                            return Err("variant child index outside alternative".into());
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
pub fn check_offsets(offsets: &[usize], children: usize) -> Result<()> {
    if offsets.first() != Some(&0)
        || offsets.last() != Some(&children)
        || offsets.windows(2).any(|p| p[0] > p[1])
    {
        return Err("invalid normalized sequence offsets".into());
    }
    Ok(())
}
pub fn load_tsv(path: &Path) -> Result<Vec<Vec<String>>> {
    Ok(fs::read_to_string(path)
        .map_err(|e| e.to_string())?
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| line.split('\t').map(str::to_owned).collect())
        .collect())
}
pub fn number<T: std::str::FromStr>(text: &str) -> Result<T> {
    text.parse().map_err(|_| format!("invalid number {text}"))
}
pub fn index(value: u64) -> Result<usize> {
    usize::try_from(value).map_err(|_| "index exceeds addressable memory".into())
}
pub fn bounded_interval(bytes: &[u8], offset: ByteOffset, length: u64) -> Result<&[u8]> {
    let end = offset
        .0
        .checked_add(length)
        .ok_or("byte interval overflow")?;
    bytes
        .get(index(offset.0)?..index(end)?)
        .ok_or("byte interval outside exported byte column".into())
}
