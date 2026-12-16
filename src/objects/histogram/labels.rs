//! TAxis stores a sparse THashList of TObjString values. Each object's
//! unique ID is its one-based bin number, independent of its list position.
use super::{Axis, Values};
use crate::objects::{
    UserInfoProperties,
    declaration::{Class, Element, USER_STRING},
    plots::{Pointers, properties},
};
use crate::resources::BudgetArray;
use crate::wire::{Encoder, K_NOT_DELETED, Wire};
use crate::{Error, ErrorKind, MemoryBudget};
use std::io::{self, Seek, Write};

static HASH_LIST: Class = Class::new(
    b"THashList",
    0,
    0xcc7e49c1,
    &[Element::base(
        b"TList",
        b"Doubly linked list",
        5,
        0x69c5c3bb,
        104,
    )],
);

pub(super) fn declarations(
    visit: &mut dyn FnMut(&'static Class) -> Result<(), Error>,
) -> Result<(), Error> {
    visit(&HASH_LIST)?;
    visit(&USER_STRING)
}

#[derive(Clone, Copy, Default)]
struct Label {
    id: u32,
    bits: u32,
    start: usize,
    end: usize,
}

pub(super) struct Labels {
    properties: UserInfoProperties,
    name: Values<u8>,
    index: Values<Label>,
    text: Values<u8>,
}

impl Labels {
    pub(super) fn read(
        axis: &mut Wire<'_>,
        budget: &MemoryBudget,
        pointers: &mut Pointers,
        bins: usize,
    ) -> Result<Option<Self>, Error> {
        let Some(mut object) = pointers.next(axis, budget, b"THashList")? else {
            return Ok(None);
        };
        let (version, mut list) = object.frame_any()?;
        if !matches!(version, 4 | 5) {
            return Err(list.unsupported("axis label list version"));
        }
        object.finish()?;
        let status = properties(&mut list)?;
        let name = Values::copy_from(list.string()?, budget)?;
        let count = list.count()?;
        if count > bins || count > list.remaining() / 26 {
            return Err(list.bad("invalid axis label count"));
        }
        let mut index = BudgetArray::filled(budget, count, Label::default(), list.origin())?;
        let start = list.at;
        for label in index.as_mut_slice() {
            let mut item = pointers
                .next(&mut list, budget, b"TObjString")?
                .ok_or_else(|| list.bad("null axis label"))?;
            let mut value = item.frame(1)?;
            item.finish()?;
            let status = properties(&mut value)?;
            let id = status.unique_id;
            if id == 0 || id as usize > bins {
                return Err(value.bad("axis label outside regular bins"));
            }
            let text = value.string()?;
            let end = value.at - start;
            *label = Label {
                id,
                bits: status.status_bits,
                start: end - text.len(),
                end,
            };
            value.finish()?;
            if list.u8()? != 0 {
                return Err(list.unsupported("axis label list options"));
            }
        }
        let text = Values::copy_from(&list.bytes[start..list.at], budget)?;
        list.finish()?;
        let labels = index.as_mut_slice();
        labels.sort_unstable_by_key(|label| label.id);
        if labels.windows(2).any(|pair| pair[0].id == pair[1].id) {
            return Err(axis.bad("duplicate axis label bin number"));
        }
        Ok(Some(Self {
            properties: status,
            name,
            index: Values::Loaded(index),
            text,
        }))
    }

    pub(super) fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let (object, _) = e.object(HASH_LIST.name)?;
        let list = e.begin_frame(5)?;
        e.tobject(
            self.properties.unique_id,
            self.properties.status_bits | K_NOT_DELETED,
        )?;
        e.string(self.name.as_slice())?;
        e.u32(self.index.as_slice().len() as u32)?;
        for label in self.index.as_slice() {
            let (item, _) = e.object(USER_STRING.name)?;
            let value = e.begin_frame(1)?;
            e.tobject(label.id, label.bits | K_NOT_DELETED)?;
            e.string(&self.text.as_slice()[label.start..label.end])?;
            e.end_frame(value)?;
            e.end_frame(item)?;
            e.u8(0)?;
        }
        e.end_frame(list)?;
        e.end_frame(object)
    }
}

impl Axis {
    pub(super) fn label(&self, bin: usize) -> Option<&[u8]> {
        let labels = self.labels.as_ref()?;
        let id = u32::try_from(bin).ok()?.checked_add(1)?;
        let index = labels.index.as_slice();
        let label = index.get(index.binary_search_by_key(&id, |label| label.id).ok()?)?;
        Some(&labels.text.as_slice()[label.start..label.end])
    }

    pub(super) fn set_labels(
        &mut self,
        values: impl IntoIterator<Item = impl AsRef<[u8]>>,
    ) -> Result<(), Error> {
        let mut index = Vec::new();
        let mut text = Vec::new();
        let mut values = values.into_iter();
        let invalid = || {
            Error::codec(
                ErrorKind::InvalidRequest,
                "expected one axis label per regular bin",
            )
        };
        for id in 1..=self.bins as u32 {
            let input = values.next().ok_or_else(invalid)?;
            let value = input.as_ref();
            if value.is_empty() {
                continue;
            }
            crate::objects::binding::validate_string(value, true)?;
            let start = text.len();
            text.extend_from_slice(value);
            index.push(Label {
                id,
                bits: 0,
                start,
                end: text.len(),
            });
        }
        if values.next().is_some() {
            return Err(invalid());
        }
        // TAxis::SetBinLabel marks a fully labeled axis as categorical and
        // extendable unless kNotAlpha is set. fBits2 is stored big-endian.
        const ALPHANUMERIC: u8 = 1;
        const EXTEND: u8 = 2;
        const NOT_ALPHA: u8 = 4;
        let flags = &mut self.display[9];
        if index.len() == self.bins && *flags & NOT_ALPHA == 0 {
            *flags |= ALPHANUMERIC | EXTEND;
        } else if *flags & ALPHANUMERIC != 0 {
            *flags &= !(ALPHANUMERIC | EXTEND);
        }
        self.labels = (!index.is_empty()).then_some(Labels {
            properties: UserInfoProperties::default(),
            name: Values::Owned(Vec::new()),
            index: Values::Owned(index),
            text: Values::Owned(text),
        });
        Ok(())
    }
}
