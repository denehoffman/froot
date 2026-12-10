use super::{
    DirectoryHandle, Handle, KeyCycle, KeyTarget, MultiFileWriter, MultiFinished, OutputTarget,
    check_extent, check_handle, declarations,
    encode::{self, Encoder},
    grow, replace_slots,
};
use crate::{
    Error, RNTupleInput, RNTupleWriteField, RNTupleWriteTarget, RNTupleWriter, Schema, WriteError,
    WriterState,
    resources::BudgetArray,
    writer::{KeyBody, KeyRecord, rntuple::CLASS},
};
use std::io::{Seek, Write};

/// A fixed-schema RNTuple declared in one open file writer.
#[derive(Clone)]
pub struct RNTupleHandle(Handle);

impl<W> MultiFinished<W> {
    pub fn rntuple_entries(&self, dataset: &RNTupleHandle) -> Result<u64, Error> {
        let index = check_handle(&self.owner, &dataset.0)?;
        Ok(self.rntuple_entries.as_slice()[index].expect("finalized RNTuple handle"))
    }
}

impl<W: Write + Seek> MultiFileWriter<W> {
    pub(in crate::writer) fn add_schema_rntuple(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        schema: &Schema,
    ) -> Result<RNTupleHandle, WriteError> {
        use crate::writer::rntuple::skim;
        self.check_open()?;
        let scratch = skim::Scratch::new(self.budget.clone());
        let fields =
            skim::targets(&scratch, schema).map_err(|error| self.with_progress(error.into()))?;
        self.add_rntuple(
            directory,
            name,
            RNTupleWriteTarget {
                fields,
                page_entries: 512,
                cluster_entries: 1024,
                registry: None,
            },
        )
    }

    pub(in crate::writer) fn append_rntuple_row(
        &mut self,
        dataset: &RNTupleHandle,
        row: &crate::ScanRow,
    ) -> Result<(), WriteError> {
        use crate::writer::rntuple::skim;
        self.check_open()?;
        let scratch = skim::Scratch::new(self.budget.clone());
        let input = skim::row_inputs(&scratch, self.rntuple_schema(dataset)?, row)
            .map_err(|error| self.with_progress(error.into()))?;
        self.append_rntuple(dataset, input)
    }

    /// Declare a new RNTuple in the file's key namespace.
    pub fn add_rntuple(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        target: RNTupleWriteTarget<'_>,
    ) -> Result<RNTupleHandle, WriteError> {
        self.add_rntuple_with_cycle(directory, name, target, KeyCycle::default())
    }

    /// Declare a new RNTuple with an explicit cycle policy in its directory.
    pub fn add_rntuple_with_cycle(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        target: RNTupleWriteTarget<'_>,
        cycle: KeyCycle,
    ) -> Result<RNTupleHandle, WriteError> {
        self.register_rntuple(directory, name, target, cycle)
            .map_err(|error| self.with_progress(error))
    }

    fn register_rntuple(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        target: RNTupleWriteTarget<'_>,
        cycle: KeyCycle,
    ) -> Result<RNTupleHandle, WriteError> {
        self.check_open()?;
        let directory = check_handle(&self.owner, &directory.0)?;
        let mut pending = self.prepare_key(directory, name, b"", CLASS, cycle)?;
        let prepared = RNTupleWriter::prepare_coordinated(
            name,
            target,
            &self.budget,
            self.config.compression,
        )?;
        let classes = declarations(
            &self.budget,
            self.declarations.classes.as_slice(),
            prepared.writer.declarations(),
        )?;
        let growth = grow(&self.budget, &self.ntuples, self.ntuple_count)?;
        let receipt = growth
            .as_ref()
            .map(|slots| BudgetArray::empty_slots(&self.budget, slots.as_slice().len()))
            .transpose()?;
        let start = self.extent;
        let index_growth = encode::key_bytes(CLASS, name, b"", true) as u64;
        check_extent(
            start,
            self.remaining_output(None, classes.as_ref().unwrap_or(&self.declarations))?
                + index_growth
                + prepared.header_bytes()
                + prepared.writer.remaining_output()?,
        )?;
        prepared
            .writer
            .admit_compression(self.compression.as_mut(), start)?;
        self.check_cancelled("registering RNTuple target")?;
        let mut output = Encoder {
            sink: self.destination.as_mut().expect("writer destination"),
            pos: start,
            base: start,
        };
        let result = prepared.write_header(&mut output, target.fields.iter().copied());
        self.extent = output.pos;
        let writer = result.map_err(|cause| {
            self.fail(Error::io("writing RNTuple header", start, 0, cause).into())
        })?;
        let index = self.ntuple_count;
        pending.key.target = KeyTarget::RNTuple(index);
        self.insert_key(pending);
        replace_slots(&mut self.ntuples, growth);
        if let Some(receipt) = receipt {
            self.ntuple_receipt = Some(receipt);
        }
        self.ntuples.as_mut_slice()[index] = Some(writer);
        self.ntuple_count += 1;
        self.index_bytes += index_growth;
        if let Some(classes) = classes {
            self.declarations = classes;
        }
        self.check_cancelled("completing RNTuple declaration")?;
        Ok(RNTupleHandle(self.handle(index)))
    }

    pub fn rntuple_schema(&self, dataset: &RNTupleHandle) -> Result<&Schema, WriteError> {
        Ok(self.rntuple(dataset)?.schema())
    }

    pub fn rntuple_entries(&self, dataset: &RNTupleHandle) -> Result<u64, WriteError> {
        Ok(self.rntuple(dataset)?.entries())
    }

    fn rntuple(&self, dataset: &RNTupleHandle) -> Result<&RNTupleWriter<W>, WriteError> {
        let index = check_handle(&self.owner, &dataset.0)
            .map_err(|error| self.with_progress(error.into()))?;
        Ok(self.ntuples.as_slice()[index]
            .as_ref()
            .expect("validated RNTuple"))
    }

    /// Append columns in the RNTuple's declared field order.
    pub fn append_rntuple(
        &mut self,
        dataset: &RNTupleHandle,
        input: &[RNTupleInput<'_>],
    ) -> Result<(), WriteError> {
        self.access_rntuple(dataset, true, |writer| writer.append_columns(input))
    }

    /// Create a hidden, linked attribute set belonging to this RNTuple.
    pub fn create_rntuple_attribute_set(
        &mut self,
        dataset: &RNTupleHandle,
        name: &[u8],
        fields: &[RNTupleWriteField<'_>],
    ) -> Result<(), WriteError> {
        self.access_rntuple(dataset, false, |writer| {
            writer.create_attribute_set(name, fields)
        })
    }

    pub fn append_rntuple_attribute(
        &mut self,
        dataset: &RNTupleHandle,
        name: &[u8],
        start: u64,
        length: u64,
        input: &[RNTupleInput<'_>],
    ) -> Result<(), WriteError> {
        self.access_rntuple(dataset, false, |writer| {
            writer.append_attribute(name, start, length, input)
        })
    }

    /// Seal an RNTuple's pending clusters and flush the incomplete file.
    pub fn flush_rntuple(&mut self, dataset: &RNTupleHandle) -> Result<(), WriteError> {
        self.access_rntuple(dataset, false, RNTupleWriter::flush)
    }

    fn access_rntuple<T>(
        &mut self,
        dataset: &RNTupleHandle,
        grows_entries: bool,
        run: impl FnOnce(&mut RNTupleWriter<W>) -> Result<T, WriteError>,
    ) -> Result<T, WriteError> {
        self.check_open()?;
        let index = check_handle(&self.owner, &dataset.0)
            .map_err(|error| self.with_progress(error.into()))?;
        let tail = self
            .remaining_output(Some(OutputTarget::RNTuple(index)), &self.declarations)
            .map_err(|error| self.with_progress(error.into()))?;
        self.run_rntuple(index, grows_entries, tail, run)
    }

    pub(super) fn run_rntuple<T>(
        &mut self,
        index: usize,
        grows_entries: bool,
        tail: u64,
        run: impl FnOnce(&mut RNTupleWriter<W>) -> Result<T, WriteError>,
    ) -> Result<T, WriteError> {
        let writer = self.ntuples.as_mut_slice()[index]
            .as_mut()
            .expect("validated RNTuple");
        let before = writer.entries();
        let result = writer.with_destination(
            &mut self.destination,
            &mut self.compression,
            &mut self.extent,
            tail,
            run,
        );
        if grows_entries {
            self.entries += writer.entries() - before;
        }
        let failed = writer.state() == WriterState::Failed;
        result.map_err(|error| {
            if failed {
                self.fail(error)
            } else {
                self.with_progress(error)
            }
        })
    }

    pub(super) fn finish_rntuples(&mut self) -> Result<(), WriteError> {
        for position in 0..self.key_count {
            let key = self.keys.as_slice()[position]
                .as_ref()
                .expect("registered key");
            let KeyTarget::RNTuple(index) = key.target else {
                continue;
            };
            let anchor = self.run_rntuple(index, false, 0, RNTupleWriter::finalize_dataset)?;
            let key = self.keys.as_slice()[position]
                .as_ref()
                .expect("registered key");
            let name = key.name.as_slice();
            let location = self.location(key, self.extent);
            let record = KeyRecord {
                class: CLASS,
                name,
                title: b"",
                decoded: anchor.len(),
                body: KeyBody::Object(&anchor),
            };
            let start = self.extent;
            let mut output = Encoder {
                sink: self.destination.as_mut().expect("writer destination"),
                pos: start,
                base: start,
            };
            let result = record.write_in(&mut output, location, None);
            self.extent = output.pos;
            let size = result.map_err(|error| self.fail(error.into()))?;
            let key = self.keys.as_mut_slice()[position]
                .as_mut()
                .expect("registered key");
            key.seek = start;
            key.payload = size;
            let writer = self.ntuples.as_slice()[index]
                .as_ref()
                .expect("registered RNTuple");
            self.ntuple_receipt
                .as_mut()
                .expect("admitted RNTuple receipt")
                .as_mut_slice()[index] = Some(writer.entries());
        }
        Ok(())
    }
}
