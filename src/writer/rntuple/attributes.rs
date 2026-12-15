use super::{
    AttributeOutput, Blob, CLASS, DatasetOutput, ExtentBudget, FieldValues, INFO_CLASS, INFO_NAME,
    INFO_TITLE, PrimitiveSlice, PrimitiveType, RNTupleFieldTarget, RNTupleInput, RNTupleWriteField,
    RNTupleWriter, WriteError, composites, encode, invalid, wire, write_at_extent,
};
use crate::{Error, ErrorKind, resources::BudgetArray};
use std::io::{Seek, Write};

impl<W: Write + Seek> RNTupleWriter<W> {
    /// Attach a schema-1.0 attribute set to this RNTuple.
    ///
    /// User fields are declared in append order. An empty schema can store
    /// ranges alone. Set names are distinct, with the `__` prefix reserved.
    pub fn create_attribute_set(
        &mut self,
        name: &[u8],
        fields: &[RNTupleWriteField<'_>],
    ) -> Result<(), WriteError> {
        self.check_open("creating RNTuple attribute set")?;
        if !valid_name(name) || self.attribute_index(name).is_some() {
            return Err(self.wrap(
                invalid("invalid or duplicate RNTuple attribute set name"),
                false,
            ));
        }
        let wrapper = [
            range_field(b"_rangeStart"),
            range_field(b"_rangeLen"),
            RNTupleWriteField::Record {
                name: b"_userData",
                fields,
            },
        ];
        let (mut data, layout) = DatasetOutput::prepare(
            &self.main.budget,
            name,
            wrapper.into_iter(),
            self.main.page_entries,
            self.main.cluster_entries,
            None,
            true,
        )
        .map_err(|error| self.wrap(error, false))?;
        let plan = self.extent_budget(None);
        let link_bytes = plan.link_bytes + wire::attribute_link_size(name);
        let end = u128::from(plan.position)
            + plan.other_finish_bytes
            + self.main.finish_bytes()
            + link_bytes as u128
            + (wire::BLOB_KEY + layout.bytes + anchor_bytes(name)) as u128
            + data.finish_bytes();
        if end > u128::from(encode::MAX_FILE_EXTENT)
            || self.main.pending_footer_bytes() + link_bytes as u128 > wire::MAX_BLOB as u128
        {
            return Err(self.wrap_with_schema(
                Error::new(
                    ErrorKind::Unsupported,
                    "RNTuple attribute links exceed the supported file or footer extent",
                    self.extent,
                    0,
                ),
                false,
                data.schema.clone(),
            ));
        }
        let growth = self
            .page_compression
            .encoder
            .as_ref()
            .map(|encoder| {
                encoder.reserve(&self.main.budget, data.max_page_bytes(), 0, self.extent)
            })
            .transpose()
            .map_err(|error| self.wrap_with_schema(error, false, data.schema.clone()))?;
        self.reserve_attribute_slot()
            .map_err(|error| self.wrap_with_schema(error, false, data.schema.clone()))?;
        if let Some(growth) = growth {
            self.page_compression
                .encoder
                .as_mut()
                .unwrap()
                .apply(growth);
        }
        let destination = self.destination.as_mut().expect("RNTuple destination");
        write_at_extent(destination, &mut self.extent, |output| {
            let position = output.pos;
            data.write_header(output, wrapper.into_iter(), layout)
                .map_err(|cause| Error::io("writing linked RNTuple header", position, 0, cause))
        })
        .map_err(|error| self.fail_with_schema(error, data.schema.clone()))?;
        let index = self.attribute_count;
        self.attributes.as_mut_slice()[index] = Some(AttributeOutput {
            data,
            anchor: Blob::default(),
        });
        self.attribute_count += 1;
        self.check_open_for("completing RNTuple attribute set creation", Some(index))
    }

    /// Append one native row for the half-open owner range `start..start + length`.
    ///
    /// The range must lie within the main entries already accepted. An empty
    /// range at the current end is valid. Each user input supplies one row.
    pub fn append_attribute(
        &mut self,
        name: &[u8],
        start: u64,
        length: u64,
        values: &[RNTupleInput<'_>],
    ) -> Result<(), WriteError> {
        let attribute = self.attribute_index(name);
        self.check_open_for("appending RNTuple attribute", attribute)?;
        let index =
            attribute.ok_or_else(|| self.wrap(invalid("unknown RNTuple attribute set"), false))?;
        let data = &self.attributes.as_slice()[index].as_ref().unwrap().data;
        let reject = |error| self.wrap_with_schema(error, false, data.schema.clone());
        if start
            .checked_add(length)
            .is_none_or(|end| end > self.entries())
        {
            return Err(reject(invalid(
                "RNTuple attribute range exceeds accepted owner entries",
            )));
        }
        let user = data.schema.fields().nth(2).expect("attribute wrapper");
        let fields = user.children().expect("attribute user record");
        if !values.is_empty() || fields.len() != 0 {
            let rows = composites::input_rows(fields, values.iter().copied()).map_err(reject)?;
            if rows != 1 {
                return Err(reject(invalid(
                    "RNTuple attribute input must supply one row",
                )));
            }
        }
        let starts = [start];
        let lengths = [length];
        let wrapper = [
            RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::U64(&starts))),
            RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::U64(&lengths))),
            RNTupleInput::Record(values),
        ];
        let extent = self.extent_budget(Some(index));
        let data = &mut self.attributes.as_mut_slice()[index].as_mut().unwrap().data;
        if let Err(error) = data.admit_composite(wrapper.into_iter(), 1, extent) {
            let schema = data.schema.clone();
            return Err(self.wrap_with_schema(error, false, schema));
        }
        self.write_dataset(Some(index), |data, output, compression| {
            data.append_composite(output, compression, wrapper.into_iter(), 1)
        })?;
        self.check_open_for("completing RNTuple attribute append", Some(index))
    }

    fn attribute_index(&self, name: &[u8]) -> Option<usize> {
        self.attributes.as_slice().iter().position(|set| {
            set.as_ref()
                .is_some_and(|set| set.data.schema.dataset_name() == name)
        })
    }

    fn reserve_attribute_slot(&mut self) -> Result<(), Error> {
        let capacity = self.attributes.as_slice().len();
        if self.attribute_count == capacity {
            let required = capacity + 1;
            let grow = required.max(capacity.saturating_mul(2));
            let budget = &self.main.budget;
            let mut replacement = match BudgetArray::empty_slots(budget, grow) {
                Err(error) if error.kind == ErrorKind::ResourceLimit && grow > required => {
                    BudgetArray::empty_slots(budget, required)?
                }
                result => result?,
            };
            replacement.as_mut_slice()[..capacity].swap_with_slice(self.attributes.as_mut_slice());
            self.attributes = replacement;
        }
        Ok(())
    }

    pub(in crate::writer) fn remaining_output(&self) -> Result<u64, Error> {
        let tail =
            self.dataset_extent_budget(None, anchor_bytes(self.main.schema.dataset_name()) as u128);
        u64::try_from(tail.other_finish_bytes + tail.link_bytes as u128 + self.main.finish_bytes())
            .map_err(|_| invalid("RNTuple remaining output exceeds the file extent"))
    }

    pub(super) fn extent_budget(&self, dataset: Option<usize>) -> ExtentBudget {
        let anchor_key = encode::key_bytes(CLASS, self.main.schema.dataset_name(), b"", true);
        let anchor = (anchor_key + wire::ANCHOR_SIZE) as u128;
        let owner_tail = match self.coordinated_tail {
            Some(tail) => u128::from(tail),
            None => {
                let container_key = encode::key_bytes(b"TFile", encode::FILE_NAME, b"", true);
                (anchor_key
                    + encode::key_bytes(INFO_CLASS, INFO_NAME, INFO_TITLE, true)
                    + self.info_size
                    + 2 * container_key
                    + 30) as u128
            }
        };
        self.dataset_extent_budget(dataset, anchor + owner_tail)
    }

    fn dataset_extent_budget(
        &self,
        dataset: Option<usize>,
        mut other_finish_bytes: u128,
    ) -> ExtentBudget {
        let mut link_bytes = 0;
        for (index, set) in self.attributes.as_slice()[..self.attribute_count]
            .iter()
            .enumerate()
        {
            let data = &set.as_ref().unwrap().data;
            let name = data.schema.dataset_name();
            link_bytes += wire::attribute_link_size(name);
            other_finish_bytes += anchor_bytes(name) as u128;
            if Some(index) != dataset {
                other_finish_bytes += data.finish_bytes();
            }
        }
        if dataset.is_some() {
            other_finish_bytes += self.main.finish_bytes() + link_bytes as u128;
            link_bytes = 0;
        }
        ExtentBudget {
            position: self.extent,
            other_finish_bytes,
            link_bytes,
        }
    }
}

fn valid_name(name: &[u8]) -> bool {
    name.len() <= i16::MAX as usize
        && encode::key_bytes(CLASS, name, b"", true) <= i16::MAX as usize
        && !name.starts_with(b"__")
        && std::str::from_utf8(name).is_ok_and(crate::rntuple::valid_name)
}

fn anchor_bytes(name: &[u8]) -> usize {
    encode::key_bytes(CLASS, name, b"", true) + wire::ANCHOR_SIZE
}

fn range_field(name: &[u8]) -> RNTupleWriteField<'_> {
    RNTupleWriteField::Native(RNTupleFieldTarget {
        name,
        primitive: PrimitiveType::U64,
        dimensions: &[],
    })
}
