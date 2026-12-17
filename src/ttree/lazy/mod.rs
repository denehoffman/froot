//! Lazy event and group views. Coordinates survive iteration independently
//! of a reader's current basket. Every access can fail, including an append.
use super::*;
use crate::FieldType;
use std::{cell::OnceCell, iter::FusedIterator};
mod input;
mod plan;
mod source;
mod value;
use plan::{Op, Plan, synthetic};
use source::Source;
use value::Value;

pub use input::TreeRow;
pub use plan::TreeView;
pub use value::TreeValue;

fn invalid(reason: &'static str) -> Error {
    Error::codec(ErrorKind::InvalidRequest, reason)
}

impl<S: ByteSource> Plan<'_, S> {
    fn count(&self, entry: u64) -> Result<usize, Error> {
        let Some(i) = self.counter else { return Ok(1) };
        let n = self.source.read(entry, i, None)?.index()?;
        if self.source.tree.metadata.branches.as_slice()[i]
            .counter
            .is_some_and(|c| n > c.maximum as usize)
        {
            return Err(Error::codec(
                ErrorKind::Malformed,
                "group count exceeds stored maximum",
            ));
        }
        Ok(n)
    }
}

impl<'a, S: ByteSource> TreeView<'a, S> {
    /// Iterate this projection in input order, flattening groups as needed.
    /// Empty groups emit no rows. No output branch is read speculatively.
    pub fn lazy_rows(&self) -> Result<LazyRows<'a, S>, Error> {
        let tree = &self.plan.source.tree;
        tree.file
            .check_cancelled("starting lazy TTree scan", tree.metadata.key_offset)?;
        Ok(LazyRows {
            plan: self.plan.clone(),
            entries: 0..tree.entries(),
            entry: 0,
            positions: 0..0,
        })
    }
}

/// A fallible iterator over lazy event rows or individual group members.
pub struct LazyRows<'a, S> {
    plan: Rc<Plan<'a, S>>,
    entries: Range<u64>,
    entry: u64,
    positions: Range<usize>,
}

impl<'a, S: ByteSource> Iterator for LazyRows<'a, S> {
    type Item = Result<LazyRow<'a, S>, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(position) = self.positions.next() {
                return Some(Ok(LazyRow::new(
                    self.plan.clone(),
                    self.entry,
                    position,
                    self.positions.end,
                )));
            }
            self.entry = self.entries.next()?;
            let tree = &self.plan.source.tree;
            let count = tree
                .file
                .check_cancelled("iterating lazy rows", tree.metadata.key_offset)
                .and_then(|_| self.plan.count(self.entry));
            match count {
                Ok(n) => self.positions = 0..n,
                Err(e) => {
                    self.entries = 0..0;
                    return Some(Err(e));
                }
            }
        }
    }
}
impl<S: ByteSource> FusedIterator for LazyRows<'_, S> {}

/// On-demand access to a single event or member of a virtual tree.
/// The row borrows its open file and may be retained across iterator advances.
pub struct LazyRow<'a, S> {
    plan: Rc<Plan<'a, S>>,
    entry: u64,
    position: usize,
    group_len: usize,
    materialized: OnceCell<BudgetArray<Option<OnceCell<Value>>>>,
}
impl<'a, S: ByteSource> LazyRow<'a, S> {
    fn new(plan: Rc<Plan<'a, S>>, entry: u64, position: usize, group_len: usize) -> Self {
        Self {
            plan,
            entry,
            position,
            group_len,
            materialized: OnceCell::new(),
        }
    }
    /// Original entry number before grouping or filtering.
    pub fn entry(&self) -> u64 {
        self.entry
    }
    /// Original zero-based group position, or `None` on an event.
    pub fn index(&self) -> Option<usize> {
        self.plan.counter.map(|_| self.position)
    }
    /// Logical output fields for this view.
    pub fn schema(&self) -> &Schema {
        &self.plan.schema
    }

    /// Visit the members of this event using a group defined on this tree.
    pub fn group(
        &self,
        group: &TreeView<'a, S>,
    ) -> Result<impl ExactSizeIterator<Item = Self> + use<'a, S>, Error> {
        if !Rc::ptr_eq(
            &self.plan.source.tree.metadata,
            &group.plan.source.tree.metadata,
        ) {
            return Err(Error::codec(
                ErrorKind::InvalidHandle,
                "group belongs to another tree",
            ));
        }
        if self.plan.counter.is_some() || group.plan.counter.is_none() {
            return Err(invalid("expected an event and a group"));
        }
        let plan = group.plan.clone();
        let entry = self.entry;
        let n = plan.count(entry)?;
        Ok((0..n).map(move |i| Self::new(plan.clone(), entry, i, n)))
    }

    /// Read a scalar or a typed object, by name or by a path such as
    /// `["beam", "fE"]`. The first access to a branch can perform I/O.
    pub fn get<T: TreeValue>(&self, path: impl crate::MemberPath) -> Result<T, Error> {
        let mut parts = path.segments();
        let name = parts
            .next()
            .ok_or_else(|| invalid("empty tree field path"))?;
        let field = crate::everyday::named_field(self.schema(), name)?;
        self.read(&field, parts)
    }

    /// Borrow an array or counted primitive sequence. For inner arrays the
    /// values are contiguous in row-major order.
    pub fn array(&self, name: impl AsRef<[u8]>) -> Result<crate::PrimitiveSlice<'_>, Error> {
        let field = crate::everyday::named_field(self.schema(), name.as_ref())?;
        if !matches!(field.shape(), Some(Shape::FixedArray(_) | Shape::Sequence)) {
            return Err(invalid("expected an array or sequence").with_field_name(field.name()));
        }
        self.column(&field)?.values()
    }

    /// Borrow one record, fetching only this field and its dependencies.
    pub fn record(&self, name: impl AsRef<[u8]>) -> Result<crate::RecordView<'_>, Error> {
        let field = crate::everyday::named_field(self.schema(), name.as_ref())?;
        self.column(&field)?.record()
    }

    /// Read by a handle resolved once on this exact output schema.
    pub fn get_field<T: TreeValue>(&self, field: &FieldHandle) -> Result<T, Error> {
        if !self.schema().contains(0, field) {
            return Err(Error::codec(
                ErrorKind::InvalidHandle,
                "field belongs to another view",
            ));
        }
        self.read(field, std::iter::empty())
    }

    fn read<'b, T: TreeValue>(
        &self,
        field: &FieldHandle,
        parts: impl Iterator<Item = &'b [u8]>,
    ) -> Result<T, Error> {
        let mut parts = parts.peekable();
        let first = parts.next();
        let member = if parts.peek().is_none() { first } else { None };
        let owned;
        let value = if let Some(cached) = self
            .materialized
            .get()
            .and_then(|columns| columns.as_slice()[field.index].as_ref()?.get())
        {
            cached
        } else {
            owned = self.resolve(field.index, member)?;
            &owned
        };
        value::get(value, field.shape(), first.into_iter().chain(parts))
            .map_err(|e| e.with_field_name(field.name()))
    }

    fn resolve(&self, field: usize, member: Option<&[u8]>) -> Result<Value, Error> {
        let source = &self.plan.source;
        match self.plan.op(field) {
            Op::Field(i) => source.read(self.entry, i, None),
            Op::Entry => Ok(Value::Scalar(crate::ScalarValue::U64(self.entry))),
            Op::Index => Ok(Value::Scalar(crate::ScalarValue::U64(self.position as u64))),
            Op::At(i) => source.read_member(
                self.entry,
                i,
                Some(self.position),
                member,
                Some(self.group_len),
            ),
            Op::Lookup {
                values,
                indices,
                grouped,
            } => {
                let index = source
                    .read_member(
                        self.entry,
                        indices,
                        grouped.then_some(self.position),
                        None,
                        grouped.then_some(self.group_len),
                    )?
                    .index()?;
                source.read_member(self.entry, values, Some(index), member, None)
            }
        }
    }
}
