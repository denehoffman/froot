use super::super::{encode::Counter, metadata, physics_metadata};
use super::{Encoder, RNTupleStreamedClass, RNTupleWriteField};
use crate::{
    BudgetBuffer, EncodeTarget, EncoderRegistry, Error, MemoryBudget, PreparedEncoder, Schema,
    resources::BudgetArray,
};
use std::io::{self, Cursor, Seek, Write};

pub(super) struct StreamedOutput {
    fields: BudgetArray<Option<RNTupleStreamedClass>>,
    encoders: [Option<PreparedEncoder>; 2],
    pub(super) dictionary: BudgetBuffer,
    scratch: BudgetBuffer,
}

impl StreamedOutput {
    pub(super) fn prepare<'a>(
        budget: &MemoryBudget,
        fields: impl ExactSizeIterator<Item = RNTupleWriteField<'a>> + Clone,
    ) -> Result<Option<Self>, Error> {
        let mut encoders = [None, None];
        let mut needed = [false; 2];
        for field in fields.clone() {
            if let Some(class) = field.streamed_class() {
                needed[class.index()] = true;
            }
        }
        if !needed.contains(&true) {
            return Ok(None);
        }
        let registry = EncoderRegistry::standard();
        let mut capacity = 0;
        for class in RNTupleStreamedClass::ALL {
            if needed[class.index()] {
                let plan = registry.prepare(
                    EncodeTarget::objectwise(class.name(), class.version()),
                    budget,
                )?;
                capacity = capacity.max(plan.encoded_capacity());
                encoders[class.index()] = Some(plan);
            }
        }
        let mut assignments = BudgetArray::filled(budget, fields.len(), None, 0)?;
        for (slot, field) in assignments.as_mut_slice().iter_mut().zip(fields) {
            *slot = field.streamed_class();
        }
        let lorentz = needed[RNTupleStreamedClass::TLorentzVector.index()];
        let write = |io| Error::io("encoding RNTuple StreamerInfo dictionary", 0, 0, io);
        let mut counter = Counter::default();
        let mut measure = Encoder {
            sink: &mut counter,
            pos: 0,
            base: 0,
        };
        write_dictionary(&mut measure, lorentz).map_err(write)?;
        let mut dictionary = budget.allocate_buffer(measure.pos as usize)?;
        let mut cursor = Cursor::new(dictionary.as_mut_slice());
        let mut output = Encoder {
            sink: &mut cursor,
            pos: 0,
            base: 0,
        };
        write_dictionary(&mut output, lorentz).map_err(write)?;
        Ok(Some(Self {
            fields: assignments,
            encoders,
            dictionary,
            scratch: budget.allocate_buffer(capacity)?,
        }))
    }

    pub(super) fn encoder(&self, field: usize) -> Option<&PreparedEncoder> {
        self.fields.as_slice()[field].and_then(|class| self.encoders[class.index()].as_ref())
    }

    pub(super) fn schemas(&self) -> impl ExactSizeIterator<Item = Option<&Schema>> + Clone {
        self.fields
            .as_slice()
            .iter()
            .enumerate()
            .map(|(index, _)| self.encoder(index).map(PreparedEncoder::schema))
    }

    pub(super) fn encode(
        &mut self,
        field: usize,
        row: crate::RecordView<'_>,
    ) -> Result<&[u8], Error> {
        let class = self.fields.as_slice()[field].expect("admitted streamed field");
        let encoder = self.encoders[class.index()]
            .as_ref()
            .expect("prepared encoder");
        let used = encoder.run(row, self.scratch.as_mut_slice())?;
        Ok(&self.scratch.as_slice()[..used])
    }
}

fn write_dictionary<W: Write + Seek>(output: &mut Encoder<'_, W>, lorentz: bool) -> io::Result<()> {
    let classes = physics_metadata::CLASSES
        .iter()
        .filter(|class| class.name == b"TVector3" || lorentz && class.name == b"TLorentzVector");
    let (list, _) = output.object(b"TList")?;
    metadata::emit_classes(output, classes)?;
    output.end_frame(list)
}
