use super::{RNTuple, RNTupleColumnId, RNTuplePhysicalColumn, read_schema::Selection};
use crate::{
    Error, ErrorKind, FieldHandle, ReadContext, Reservation, io::ByteSource,
    resources::BudgetArray, schema::MemberSelection,
};
use std::rc::Rc;

pub(super) struct MemberProjection {
    pub(super) layout: MemberSelection,
    lanes: BudgetArray<RNTupleColumnId>,
    _charge: Reservation,
}

impl MemberProjection {
    pub(super) fn lane_count(&self) -> usize {
        self.lanes.as_slice().len()
    }

    pub(super) fn lane_slot(&self, column: RNTupleColumnId) -> usize {
        self.lanes
            .as_slice()
            .binary_search_by_key(&column.index(), |lane| lane.index())
            .expect("projected RNTuple column")
    }

    pub(super) fn primary(&self) -> RNTupleColumnId {
        self.lanes.as_slice()[0]
    }

    pub(super) fn needs<S>(&self, ntuple: &RNTuple<'_, S>, column: RNTuplePhysicalColumn) -> bool {
        let contains = |id: usize| {
            self.lanes
                .as_slice()
                .binary_search_by_key(&(id as u32), |lane| lane.index())
                .is_ok()
        };
        let id = column.id.index() as usize;
        if contains(id) {
            return true;
        }
        let Some(routes) = &ntuple.header.routes else {
            return false;
        };
        let set = routes.field(column.field);
        let Some(lane) = set.ids.iter().position(|&candidate| candidate == id) else {
            return false;
        };
        set.representations()
            .any(|ids| contains(ids[lane % set.width]))
    }
}

impl<'a, S: ByteSource> RNTuple<'a, S> {
    /// Select members of a native field. Pass one literal name per path segment.
    /// Records, collection axes, and choice states remain in the output.
    pub fn prepare_members(
        &self,
        root: &FieldHandle,
        paths: &[&[&[u8]]],
    ) -> Result<super::RNTuplePreparedRead<'_, 'a, S>, Error> {
        self.prepare_native_members(root, paths)
            .map_err(|mut error| {
                error.read_context.get_or_insert_with(|| ReadContext {
                    dataset_key_offset: self.key_offset,
                    field_index: self.schema().owns(root).then_some(root.index),
                    entries: None,
                    accounting: self.file.accounting(),
                });
                error
            })
    }

    fn prepare_native_members(
        &self,
        root: &FieldHandle,
        paths: &[&[&[u8]]],
    ) -> Result<super::RNTuplePreparedRead<'_, 'a, S>, Error> {
        let mut plan = self.prepare(root)?;
        let invalid = || {
            Error::new(
                ErrorKind::Unsupported,
                "member projection requires native RNTuple fields",
                self.key_offset,
                0,
            )
        };
        if matches!(plan.selection, Selection::Streamed(..)) {
            return Err(invalid());
        }
        let budget = self.file.memory_budget();
        let layout = MemberSelection::prepare(root, &budget, paths)?;
        let columns = || {
            layout.sources.as_slice().iter().flat_map(|&index| {
                self.read_schema.fields.as_slice()[index]
                    .selection
                    .into_iter()
                    .flat_map(Selection::dependencies)
            })
        };
        let count = columns().count();
        if count == 0 {
            return Err(invalid());
        }
        let mut lanes =
            BudgetArray::filled(&budget, count, RNTupleColumnId::default(), self.key_offset)?;
        for (lane, column) in lanes.as_mut_slice().iter_mut().zip(columns()) {
            *lane = column.id;
        }
        lanes
            .as_mut_slice()
            .sort_unstable_by_key(|lane| lane.index());
        let charge =
            budget.reserve((size_of::<MemberProjection>() + 2 * size_of::<usize>()) as u64)?;
        self.file
            .check_cancelled("preparing RNTuple members", self.key_offset)?;
        plan.members = Some(Rc::new(MemberProjection {
            layout,
            lanes,
            _charge: charge,
        }));
        Ok(plan)
    }
}
