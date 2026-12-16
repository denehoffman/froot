//! The STAR table streamer uses a bare version followed by a descriptor
//! pointer, a counted dataset and fixed-width rows. Descriptor fields use
//! big-endian integers even when the host is little endian.
use super::*;
use crate::{PrimitiveType, ScalarValue};
use std::rc::Rc;

mod event;
pub use event::StIOEvent;

/// Named STAR data with an optional list or array of child datasets.
pub struct TDataSet {
    named: Name,
    linked: bool,
    children: Option<Children>,
}

#[derive(Clone, Copy, PartialEq)]
enum Owner {
    Key,
    Pointer(usize),
}

struct Children {
    object: TObject,
    name: TString,
    lower_bound: Option<i32>,
    items: Values<Option<(TDataSet, Option<TString>)>>,
}

impl TDataSet {
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.named.title.as_slice()
    }
    pub fn children(&self) -> impl Iterator<Item = &TDataSet> {
        self.children
            .iter()
            .flat_map(|c| c.items.as_slice().iter().flatten().map(|(d, _)| d))
    }

    // Parent links are back-references to the immediate enclosing object.
    // Keep the relationship without owning a cyclic Rust object graph.
    fn load_at(
        w: &mut Wire<'_>,
        input: &mut Input,
        parent: Option<Owner>,
        position: Owner,
    ) -> Result<Self, Error> {
        let mut b = w.frame(1)?;
        let named = Name::read(&mut b, &input.budget)?;
        let linked = if parent == Some(Owner::Key) && b.clone().u32()? == 1 {
            // ROOT reserves tag 1 for the enclosing standalone object.
            b.u32()?;
            true
        } else {
            match input.pointers.pointer(&mut b, &input.budget)? {
                Pointer::Null => false,
                Pointer::Reference(at) if Some(Owner::Pointer(at)) == parent => true,
                _ => return Err(b.unsupported("external TDataSet parent")),
            }
        };
        let children = match input.pointers.pointer(&mut b, &input.budget)? {
            Pointer::Null => None,
            Pointer::Object { class, mut body } => {
                let mut list = match class {
                    b"TList" => body.frame(5)?,
                    b"TObjArray" => body.frame(3)?,
                    _ => return Err(body.unsupported("TDataSet child collection")),
                };
                let object = TObject::read(&mut list, input)?;
                let name = TString::read(&mut list, input)?;
                let n = list.count()?;
                let lower_bound = (class == b"TObjArray")
                    .then(|| list.u32().map(|x| x as i32))
                    .transpose()?;
                if n > list.remaining() / 4 {
                    return Err(list.bad("TDataSet child count"));
                }
                let mut items = BudgetArray::empty_slots(&input.budget, n)?;
                for child in items.as_mut_slice() {
                    let at = list.at;
                    let mut bytes = input
                        .pointers
                        .next(&mut list, &input.budget, Self::NAME)?
                        .ok_or_else(|| list.unsupported("sparse TDataSet children"))?;
                    let data = input.nested(&mut bytes, |w, i| {
                        Self::load_at(w, i, Some(position), Owner::Pointer(at))
                    })?;
                    bytes.finish()?;
                    let option = lower_bound
                        .is_none()
                        .then(|| TString::read(&mut list, input))
                        .transpose()?;
                    *child = Some((data, option));
                }
                list.finish()?;
                body.finish()?;
                Some(Children {
                    object,
                    name,
                    lower_bound,
                    items: Values::Loaded(items),
                })
            }
            Pointer::Reference(_) => return Err(b.unsupported("shared TDataSet child list")),
        };
        b.finish()?;
        Ok(Self {
            named,
            linked,
            children,
        })
    }

    fn store_at<W: Write + Seek>(
        &self,
        e: &mut Encoder<'_, W>,
        parent: u32,
        tag: u32,
    ) -> io::Result<()> {
        let start = e.begin_frame(1)?;
        self.named.write(e)?;
        e.u32(if self.linked { parent } else { 0 })?;
        if let Some(children) = &self.children {
            let (class, version) = if children.lower_bound.is_some() {
                (b"TObjArray".as_slice(), 3)
            } else {
                (b"TList".as_slice(), 5)
            };
            let (pointer, _) = e.object(class)?;
            let list = e.begin_frame(version)?;
            children.object.write(e)?;
            children.name.write(e)?;
            e.u32(children.items.as_slice().len() as u32)?;
            if let Some(lower) = children.lower_bound {
                lower.encode(e)?;
            }
            for (child, option) in children.items.as_slice().iter().flatten() {
                let (member, child_tag) = e.object(Self::NAME)?;
                child.store_at(e, tag, child_tag)?;
                e.end_frame(member)?;
                if let Some(option) = option {
                    option.write(e)?;
                }
            }
            e.end_frame(list)?;
            e.end_frame(pointer)?;
        } else {
            e.u32(0)?;
        }
        e.end_frame(start)
    }
}

impl Model for TDataSet {
    const NAME: &'static [u8] = b"TDataSet";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        Self::load_at(w, input, None, Owner::Key)
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        self.store_at(e, 0, 1)
    }
}

struct Extent {
    capacity: u32,
    rows: usize,
    width: usize,
}

impl Extent {
    fn read(w: &mut Wire<'_>) -> Result<Self, Error> {
        let capacity = w.count()?;
        let rows = usize::try_from(w.u64()?).map_err(|_| w.bad("TTable row count"))?;
        let width = usize::try_from(w.u64()?).map_err(|_| w.bad("TTable row width"))?;
        if rows > capacity || width == 0 || rows > w.remaining() / width {
            return Err(w.bad("TTable row extent"));
        }
        Ok(Self {
            capacity: capacity as u32,
            rows,
            width,
        })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.u32(self.capacity)?;
        e.u64(self.rows as u64)?;
        e.u64(self.width as u64)
    }
}

/// One scalar or fixed array within a STAR table row.
pub struct TTableColumn {
    name: [u8; 32],
    axes: [u32; 3],
    offset: u32,
    size: u32,
    dimensions: u32,
    code: u32,
    primitive: PrimitiveType,
}

impl TTableColumn {
    pub fn name(&self) -> &[u8] {
        self.name.split(|&c| c == 0).next().unwrap()
    }
    pub fn shape(&self) -> &[u32] {
        &self.axes[..self.dimensions as usize]
    }
    pub fn primitive(&self) -> PrimitiveType {
        self.primitive
    }

    fn read(w: &mut Wire<'_>) -> Result<Self, Error> {
        let name = w.take(32)?.try_into().unwrap();
        let axes = [w.u32()?, w.u32()?, w.u32()?];
        let offset = w.u32()?;
        let size = w.u32()?;
        let width = w.u32()?;
        let dimensions = w.u32()?;
        let code = w.u32()?;
        let primitive = match code {
            1 => PrimitiveType::F32,
            2 => PrimitiveType::I32,
            3 => PrimitiveType::I64,
            4 => PrimitiveType::I16,
            5 => PrimitiveType::F64,
            6 => PrimitiveType::U32,
            7 => PrimitiveType::U64,
            8 => PrimitiveType::U16,
            9 | 10 => PrimitiveType::U8,
            12 => PrimitiveType::Bool,
            _ => return Err(w.unsupported("TTable column type")),
        };
        let shape = axes
            .get(..dimensions as usize)
            .ok_or_else(|| w.bad("TTable array rank"))?;
        if width as usize != primitive.width()
            || size == 0
            || shape.iter().try_fold(width, |n, &axis| n.checked_mul(axis)) != Some(size)
        {
            return Err(w.bad("TTable column width"));
        }
        Ok(Self {
            name,
            axes,
            offset,
            size,
            dimensions,
            code,
            primitive,
        })
    }

    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.bytes(&self.name)?;
        for n in self.axes {
            e.u32(n)?;
        }
        e.u32(self.offset)?;
        e.u32(self.size)?;
        e.u32(self.primitive.width() as u32)?;
        e.u32(self.dimensions)?;
        e.u32(self.code)
    }
}

/// A version 4 STAR schema, including per-column comments.
pub struct TTableDescriptor {
    pub dataset: TDataSet,
    extent: Extent,
    columns: Values<Option<TTableColumn>>,
}

fn version(w: &mut Wire<'_>) -> Result<(), Error> {
    if w.u16()? != 4 {
        return Err(w.unsupported("STAR table version"));
    }
    Ok(())
}

impl TTableDescriptor {
    pub fn columns(&self) -> impl Iterator<Item = &TTableColumn> {
        self.columns.as_slice().iter().flatten()
    }

    fn load_at(w: &mut Wire<'_>, input: &mut Input, at: Option<usize>) -> Result<Self, Error> {
        version(w)?;
        let dataset = TDataSet::load_at(w, input, None, at.map_or(Owner::Key, Owner::Pointer))?;
        let extent = Extent::read(w)?;
        if extent.width != 64 {
            return Err(w.unsupported("TTableDescriptor column layout"));
        }
        let mut columns = BudgetArray::empty_slots(&input.budget, extent.rows)?;
        for column in columns.as_mut_slice() {
            *column = Some(TTableColumn::read(w)?);
        }
        Ok(Self {
            dataset,
            extent,
            columns: Values::Loaded(columns),
        })
    }

    fn store_at<W: Write + Seek>(&self, e: &mut Encoder<'_, W>, tag: u32) -> io::Result<()> {
        e.u16(4)?;
        self.dataset.store_at(e, 0, tag)?;
        self.extent.write(e)?;
        for column in self.columns() {
            column.write(e)?;
        }
        Ok(())
    }
}

impl Model for TTableDescriptor {
    const NAME: &'static [u8] = b"TTableDescriptor";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        Self::load_at(w, input, None)
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        self.store_at(e, 1)
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        self.dataset.visit(v)
    }
}

struct Descriptor {
    source: usize,
    schema: TTableDescriptor,
    _charge: crate::Reservation,
}

/// A version 4 STAR table. Rows retain the declared offsets and widths.
pub struct TTable {
    pub dataset: TDataSet,
    descriptor: Rc<Descriptor>,
    extent: Extent,
    rows: Values<u8>,
}

impl TTable {
    pub fn schema(&self) -> &TTableDescriptor {
        &self.descriptor.schema
    }
    pub fn len(&self) -> usize {
        self.extent.rows
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Read a scalar or one element of a flattened array. Use index zero for scalars.
    pub fn get(
        &self,
        row: usize,
        name: impl AsRef<[u8]>,
        index: usize,
    ) -> Result<ScalarValue, Error> {
        let column = self
            .schema()
            .columns()
            .find(|c| c.name() == name.as_ref())
            .ok_or_else(|| invalid("unknown TTable column"))?;
        let width = column.primitive.width();
        if row >= self.len() || index >= column.size as usize / width {
            return Err(invalid("TTable row or element index out of range"));
        }
        let start = row * self.extent.width + column.offset as usize + index * width;
        ScalarValue::from_wire(
            column.primitive,
            &self.rows.as_slice()[start..start + width],
        )
    }

    fn load_with(
        w: &mut Wire<'_>,
        input: &mut Input,
        lookup: impl FnOnce(usize) -> Option<Rc<Descriptor>>,
    ) -> Result<Self, Error> {
        version(w)?;
        let source = w.at;
        let descriptor = match input.pointers.pointer(w, &input.budget)? {
            Pointer::Object {
                class: b"TTableDescriptor",
                mut body,
            } => {
                let charge = input
                    .budget
                    .reserve((size_of::<Descriptor>() + 2 * size_of::<usize>()) as u64)?;
                let schema = TTableDescriptor::load_at(&mut body, input, Some(source))?;
                body.finish()?;
                Rc::new(Descriptor {
                    source,
                    schema,
                    _charge: charge,
                })
            }
            Pointer::Reference(at) => {
                lookup(at).ok_or_else(|| w.bad("unknown TTableDescriptor reference"))?
            }
            _ => return Err(w.unsupported("TTable descriptor class")),
        };
        let dataset = TDataSet::read(w, input)?;
        let extent = Extent::read(w)?;
        for column in descriptor.schema.columns() {
            if u64::from(column.offset) + u64::from(column.size) > extent.width as u64 {
                return Err(w.bad("TTable column outside row"));
            }
        }
        let rows = Values::copy_from(w.take(extent.rows * extent.width)?, &input.budget)?;
        Ok(Self {
            dataset,
            descriptor,
            extent,
            rows,
        })
    }

    fn store_with<W: Write + Seek>(
        &self,
        e: &mut Encoder<'_, W>,
        previous: Option<u32>,
    ) -> io::Result<u32> {
        e.u16(4)?;
        let tag = if let Some(tag) = previous {
            e.u32(tag)?;
            tag
        } else {
            let (start, tag) = e.object(TTableDescriptor::NAME)?;
            self.schema().store_at(e, tag)?;
            e.end_frame(start)?;
            tag
        };
        self.dataset.write(e)?;
        self.extent.write(e)?;
        e.bytes(self.rows.as_slice())?;
        Ok(tag)
    }
}

impl Model for TTable {
    const NAME: &'static [u8] = b"TTable";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        Self::load_with(w, input, |_| None)
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        self.store_with(e, None).map(drop)
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        self.dataset.visit(v)
    }
}
