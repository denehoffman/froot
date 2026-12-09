use super::super::{encode::Counter, metadata};
use super::{Encoder, RNTupleStreamedClass, RNTupleWriteField, wire};
use crate::{
    BudgetBuffer, ClassDeclaration, EncodeTarget, EncoderRegistry, Error, ErrorKind, MemoryBudget,
    MetadataClass, PreparedEncoder, Schema, TargetClass, decoder::clones, resources::BudgetArray,
};
use std::io::{self, Cursor, Seek, Write};

pub(super) struct StreamedOutput {
    encoders: BudgetArray<Option<PreparedEncoder>>,
    pub(super) dictionary: BudgetBuffer,
    pub(super) declarations: BudgetArray<Option<&'static ClassDeclaration>>,
    scratch: BudgetBuffer,
}

impl StreamedOutput {
    pub(super) fn prepare<'a>(
        budget: &MemoryBudget,
        fields: impl ExactSizeIterator<Item = RNTupleWriteField<'a>> + Clone,
        supplied: Option<&EncoderRegistry>,
    ) -> Result<Option<Self>, Error> {
        if !fields
            .clone()
            .any(|field| field.streamed_target().is_some())
        {
            return Ok(None);
        }
        let standard;
        let registry = if let Some(registry) = supplied {
            registry
        } else {
            standard = EncoderRegistry::standard();
            &standard
        };
        let mut encoders: BudgetArray<Option<PreparedEncoder>> =
            BudgetArray::empty_slots(budget, fields.len())?;
        let mut capacity = 0;
        for (field_index, field) in fields.enumerate() {
            let Some(target) = field.streamed_target() else {
                continue;
            };
            if matches!(field, RNTupleWriteField::CustomStreamed { .. }) && supplied.is_none() {
                return Err(Error::codec(
                    ErrorKind::Unsupported,
                    "custom RNTuple output requires an explicit encoder registry",
                ));
            }
            if std::str::from_utf8(target.name).is_err() || target.name.contains(&0) {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "invalid ROOT-streamed RNTuple target name",
                ));
            }
            let plan = registry.prepare(target, budget)?;
            let class = plan.target();
            let builtin_clones = clones::admits(MetadataClass {
                name: class.name(),
                version: class.version(),
                checksum: Some(class.checksum()),
            }) && plan.element_target().is_some_and(qualified_physics);
            if !(class.is_external() || qualified_physics(class) || builtin_clones) {
                return Err(Error::codec(
                    ErrorKind::Unsupported,
                    "RNTuple target has no admitted streamed class declaration",
                ));
            }
            capacity = capacity.max(plan.encoded_capacity());
            encoders.as_mut_slice()[field_index] = Some(plan);
        }
        let declarations = collect_declarations(budget, encoders.as_slice())?;
        let dictionary =
            encode_dictionary(budget, declarations.as_slice().iter().flatten().copied())?;
        Ok(Some(Self {
            encoders,
            dictionary,
            declarations,
            scratch: budget.allocate_buffer(capacity)?,
        }))
    }

    pub(super) fn encoder(&self, field: usize) -> Option<&PreparedEncoder> {
        self.encoders.as_slice()[field].as_ref()
    }

    pub(super) fn target_for(&self, target: EncodeTarget<'_>) -> TargetClass {
        self.encoders
            .as_slice()
            .iter()
            .flatten()
            .map(PreparedEncoder::target)
            .find(|declared| declared.name() == target.name && declared.version() == target.version)
            .expect("prepared RNTuple target")
    }

    pub(super) fn schemas(&self) -> impl ExactSizeIterator<Item = Option<&Schema>> + Clone {
        self.encoders
            .as_slice()
            .iter()
            .map(|plan| plan.as_ref().map(PreparedEncoder::schema))
    }

    pub(super) fn encode(
        &mut self,
        field: usize,
        row: crate::RecordView<'_>,
    ) -> Result<&[u8], Error> {
        let encoder = self.encoders.as_slice()[field]
            .as_ref()
            .expect("admitted streamed field");
        let used = encoder.run(row, self.scratch.as_mut_slice())?;
        Ok(&self.scratch.as_slice()[..used])
    }
}

fn qualified_physics(class: TargetClass) -> bool {
    RNTupleStreamedClass::from_descriptor(
        class.name(),
        u32::from(class.version()),
        Some(class.checksum()),
    )
    .is_some()
}

fn collect_declarations(
    budget: &MemoryBudget,
    encoders: &[Option<PreparedEncoder>],
) -> Result<BudgetArray<Option<&'static ClassDeclaration>>, Error> {
    let mut capacity = 0usize;
    for plan in encoders.iter().flatten() {
        plan.visit_streamer_declarations(&mut |_| {
            capacity = capacity.checked_add(1).ok_or_else(|| {
                Error::codec(
                    ErrorKind::ResourceLimit,
                    "RNTuple StreamerInfo inventory capacity",
                )
            })?;
            Ok(())
        })?;
    }
    let mut inventory: BudgetArray<Option<&ClassDeclaration>> =
        BudgetArray::filled(budget, capacity, None, 0)?;
    let mut count = 0;
    for plan in encoders.iter().flatten() {
        plan.visit_streamer_declarations(&mut |declaration| {
            if let Some(existing) = inventory.as_slice()[..count]
                .iter()
                .flatten()
                .find(|class| {
                    class.name == declaration.name && class.version == declaration.version
                })
            {
                if *existing != declaration {
                    return Err(Error::codec(
                        ErrorKind::InvalidRequest,
                        "conflicting RNTuple StreamerInfo class declarations",
                    ));
                }
            } else {
                inventory.as_mut_slice()[count] = Some(declaration);
                count += 1;
            }
            Ok(())
        })?;
    }
    let entries = &mut inventory.as_mut_slice()[..count];
    entries.sort_unstable_by_key(|class| class.map(|class| (class.name, class.version)));
    Ok(inventory)
}

fn encode_dictionary(
    budget: &MemoryBudget,
    classes: impl Iterator<Item = &'static ClassDeclaration> + Clone,
) -> Result<BudgetBuffer, Error> {
    let write = |io| Error::io("encoding RNTuple StreamerInfo dictionary", 0, 0, io);
    let mut counter = Counter::default();
    let mut measure = Encoder {
        sink: &mut counter,
        pos: 0,
        base: 0,
    };
    write_dictionary(&mut measure, classes.clone()).map_err(write)?;
    if measure.pos > wire::MAX_BLOB as u64
        || wire::footer_size(0, measure.pos as usize) > wire::MAX_BLOB
    {
        return Err(Error::codec(
            ErrorKind::Unsupported,
            "RNTuple StreamerInfo dictionary exceeds the footer blob",
        ));
    }
    let mut dictionary = budget.allocate_buffer(measure.pos as usize)?;
    let mut cursor = Cursor::new(dictionary.as_mut_slice());
    let mut output = Encoder {
        sink: &mut cursor,
        pos: 0,
        base: 0,
    };
    write_dictionary(&mut output, classes).map_err(write)?;
    Ok(dictionary)
}

fn write_dictionary<W: Write + Seek>(
    output: &mut Encoder<'_, W>,
    classes: impl Iterator<Item = &'static ClassDeclaration> + Clone,
) -> io::Result<()> {
    let (list, _) = output.object(b"TList")?;
    metadata::emit_classes(output, classes)?;
    output.end_frame(list)
}
