//! THROWAWAY external client: no access to prototype library private storage.
use ergonomic_model::*;
use std::{
    io::{Cursor, Write},
    sync::Arc,
};

struct Energy;
impl EventMapping for Energy {
    type Binding = BoundField;
    type Columns<'a> = &'a [f64];
    type View<'a> = &'a f64;
    fn bind(schema: &Schema, projection: &mut Projection) -> Result<Self::Binding> {
        projection.select(schema.field(&[b"p4", b"fE"])?)
    }
    fn bind_batch<'a>(binding: &BoundField, batch: &'a Batch) -> Result<&'a [f64]> {
        batch.f64(*binding)
    }
    fn view<'a>(columns: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        &columns[row]
    }
}
struct FourVector;
#[derive(Debug)]
struct FourVectorView<'a> {
    px: &'a f64,
    py: &'a f64,
    pz: &'a f64,
    energy: &'a f64,
}
#[derive(Debug)]
struct OwnedFourVector {
    px: f64,
    py: f64,
    pz: f64,
    energy: f64,
}
impl FourVectorView<'_> {
    fn to_owned(&self) -> OwnedFourVector {
        OwnedFourVector {
            px: *self.px,
            py: *self.py,
            pz: *self.pz,
            energy: *self.energy,
        }
    }
}
impl EventMapping for FourVector {
    type Binding = [BoundField; 4];
    type Columns<'a> = [&'a [f64]; 4];
    type View<'a> = FourVectorView<'a>;
    fn bind(schema: &Schema, projection: &mut Projection) -> Result<Self::Binding> {
        Ok([
            projection.select(schema.field(&[b"p4", b"fP", b"fX"])?)?,
            projection.select(schema.field(&[b"p4", b"fP", b"fY"])?)?,
            projection.select(schema.field(&[b"p4", b"fP", b"fZ"])?)?,
            projection.select(schema.field(&[b"p4", b"fE"])?)?,
        ])
    }
    fn bind_batch<'a>(binding: &Self::Binding, batch: &'a Batch) -> Result<Self::Columns<'a>> {
        Ok([
            batch.f64(binding[0])?,
            batch.f64(binding[1])?,
            batch.f64(binding[2])?,
            batch.f64(binding[3])?,
        ])
    }
    fn view<'a>(columns: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        FourVectorView {
            px: &columns[0][row],
            py: &columns[1][row],
            pz: &columns[2][row],
            energy: &columns[3][row],
        }
    }
}
impl WriteMapping for FourVector {
    type Row = OwnedFourVector;
    type Binding = [FieldKey; 4];
    fn bind_target(target: &Schema) -> Result<Self::Binding> {
        let fields = [
            target.field(&[b"p4", b"fP", b"fX"])?,
            target.field(&[b"p4", b"fP", b"fY"])?,
            target.field(&[b"p4", b"fP", b"fZ"])?,
            target.field(&[b"p4", b"fE"])?,
        ];
        for field in fields {
            if target.kind(field)? != Kind::F64 {
                return Err(Error::Type);
            }
        }
        Ok(fields)
    }
    fn append_row(
        binding: &Self::Binding,
        row: &Self::Row,
        output: &mut RowBuilder<'_>,
    ) -> Result<()> {
        output.f64(binding[0], row.px)?;
        output.f64(binding[1], row.py)?;
        output.f64(binding[2], row.pz)?;
        output.f64(binding[3], row.energy)
    }
}
struct IncompleteRows;
impl WriteMapping for IncompleteRows {
    type Row = OwnedFourVector;
    type Binding = FieldKey;
    fn bind_target(target: &Schema) -> Result<Self::Binding> {
        target.field(&[b"p4", b"fE"])
    }
    fn append_row(
        binding: &Self::Binding,
        row: &Self::Row,
        output: &mut RowBuilder<'_>,
    ) -> Result<()> {
        output.f64(*binding, row.energy)
    }
}
struct FailSecondRow;
impl WriteMapping for FailSecondRow {
    type Row = OwnedFourVector;
    type Binding = <FourVector as WriteMapping>::Binding;
    fn bind_target(target: &Schema) -> Result<Self::Binding> {
        <FourVector as WriteMapping>::bind_target(target)
    }
    fn append_row(
        binding: &Self::Binding,
        row: &Self::Row,
        output: &mut RowBuilder<'_>,
    ) -> Result<()> {
        if row.energy == 20. {
            return Err(Error::Bounds);
        }
        <FourVector as WriteMapping>::append_row(binding, row, output)
    }
}
fn p4_schema() -> Arc<Schema> {
    Arc::new(Schema::new(vec![
        Field::new(&[b"p4", b"fP", b"fX"], Kind::F64),
        Field::new(&[b"p4", b"fP", b"fY"], Kind::F64),
        Field::new(&[b"p4", b"fP", b"fZ"], Kind::F64),
        Field::new(&[b"p4", b"fE"], Kind::F64),
        Field::new(&[b"literal.name"], Kind::F64),
    ]))
}
fn synthetic_columns(delta: f64) -> Vec<Column> {
    vec![
        Column::F64(vec![1. + delta, 2. + delta].into()),
        Column::F64(vec![3., 4.].into()),
        Column::F64(vec![5., 6.].into()),
        Column::F64(vec![10. + delta, 20. + delta].into()),
        Column::F64(vec![99., 98.].into()),
    ]
}

// Encoder deliberately emits only toy component bytes, never a ROOT class body.
struct FourVectorEncoder {
    schema: Schema,
}
impl EncodePlan for FourVectorEncoder {
    fn input_schema(&self) -> &Schema {
        &self.schema
    }
    fn target(&self) -> (&[u8], u16) {
        (b"TLorentzVector", 4)
    }
    fn encode(&self, input: &ArrayView<'_>, output: &mut dyn Write) -> Result<()> {
        for row in 0..input.rows() {
            for node in 0..4 {
                output.write_all(&input.f64(node)?[row].to_be_bytes())?;
            }
        }
        Ok(())
    }
}
struct FourVectorFactory;
impl EncoderFactory for FourVectorFactory {
    fn prepare(&self, version: u16) -> Result<Box<dyn EncodePlan>> {
        if version != 4 {
            return Err(Error::Unsupported(version));
        }
        let schema = p4_schema();
        Ok(Box::new(FourVectorEncoder {
            schema: Schema::new(schema.fields[..4].to_vec()),
        }))
    }
}

struct UserStreamer;
struct UserEncoderFactory;
struct UserEncoder {
    schema: Schema,
}
impl EncoderFactory for UserEncoderFactory {
    fn prepare(&self, version: u16) -> Result<Box<dyn EncodePlan>> {
        if version != 2 {
            return Err(Error::Unsupported(version));
        }
        Ok(Box::new(UserEncoder {
            schema: Schema::new(vec![
                Field::new(&[b"id"], Kind::I32),
                Field::new(&[b"energy"], Kind::F64),
            ]),
        }))
    }
}
impl EncodePlan for UserEncoder {
    fn input_schema(&self) -> &Schema {
        &self.schema
    }
    fn target(&self) -> (&[u8], u16) {
        (b"UserRecord", 2)
    }
    fn encode(&self, input: &ArrayView<'_>, output: &mut dyn Write) -> Result<()> {
        for row in 0..input.rows() {
            output.write_all(&input.f64(1)?[row].to_be_bytes())?;
            output.write_all(&input.i32(0)?[row].to_be_bytes())?;
        }
        Ok(())
    }
}
struct FailingEncoder {
    schema: Schema,
}
impl EncodePlan for FailingEncoder {
    fn input_schema(&self) -> &Schema {
        &self.schema
    }
    fn target(&self) -> (&[u8], u16) {
        (b"TLorentzVector", 4)
    }
    fn encode(&self, _: &ArrayView<'_>, output: &mut dyn Write) -> Result<()> {
        output.write_all(b"PARTIAL")?;
        Err(Error::Failed)
    }
}
struct UserPlan {
    version: u16,
    schema: Arc<Schema>,
}
impl DecoderFactory for UserStreamer {
    fn prepare(&self, version: u16) -> Result<Box<dyn DecodePlan>> {
        if version != 1 && version != 2 {
            return Err(Error::Unsupported(version));
        }
        Ok(Box::new(UserPlan {
            version,
            schema: Arc::new(Schema::new(vec![
                Field::new(&[b"id"], Kind::I32),
                Field::new(&[b"energy"], Kind::F64),
            ])),
        }))
    }
}
impl DecodePlan for UserPlan {
    fn output_schema(&self) -> Arc<Schema> {
        self.schema.clone()
    }
    fn decode(&self, input: &mut DecodeInput<'_>, output: &mut ArrayBuilder) -> Result<()> {
        let (id, energy) = if self.version == 1 {
            (input.i32()?, input.f64()?)
        } else {
            let energy = input.f64()?;
            (input.i32()?, energy)
        };
        input.complete()?;
        output.columns = vec![
            Column::I32(vec![id].into()),
            Column::F64(vec![energy].into()),
        ];
        Ok(())
    }
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    println!(
        "THROWAWAY — synthetic columns/toy serialization, no ROOT file I/O or memory-bound proof\n"
    );
    let schema = p4_schema();
    let mut projection = Projection::new(schema.clone());
    let energy = Energy::bind(&schema, &mut projection)?;
    let projected_plan = projection.prepare();
    let retained = projected_plan.synthetic_batch(100, 2, synthetic_columns(0.))?;
    let next = projected_plan.synthetic_batch(102, 2, synthetic_columns(100.))?;
    println!(
        "projected entry ranges: {}..{}, {}..{}",
        retained.first_entry,
        retained.first_entry + retained.rows() as u64,
        next.first_entry,
        next.first_entry + next.rows() as u64
    );
    println!("dynamic available paths: {:?}", retained.available_paths());
    println!("dynamic energy slice: {:?}", retained.f64(energy)?);
    let view = {
        let temporary_binding = energy;
        let mut temporary_rows = retained.typed::<Energy>(&temporary_binding)?;
        temporary_rows.next().ok_or(Error::Bounds)?
    };
    drop(projected_plan); // View remains live after temporary binding/rows and source plan drop.
    println!("retained typed view after temporary owners dropped: {view}");
    println!(
        "typed/dynamic view shares the same value storage: {}",
        std::ptr::eq(view, &retained.f64(energy)?[0])
    );
    println!(
        "next batch typed energies: {:?}",
        next.typed::<Energy>(&energy)?.copied().collect::<Vec<_>>()
    );
    println!(
        "literal dotted name is one segment: {:?}",
        schema.field(&[b"literal.name"])
    );
    println!(
        "invented hierarchy is rejected: {:?}",
        schema.field(&[b"literal", b"name"])
    );

    let mut full_projection = Projection::new(schema.clone());
    let full_binding = FourVector::bind(&schema, &mut full_projection)?;
    let complete = full_projection
        .prepare()
        .synthetic_batch(100, 2, synthetic_columns(0.))?;
    println!(
        "foreign-plan binding rejected: {:?}",
        retained.typed::<FourVector>(&full_binding).err()
    );
    let mut writer = Writer::new(Cursor::new(Vec::new()), FourVectorFactory.prepare(4)?)?;
    println!(
        "partial projection cannot write complete target: {:?}",
        writer.append(&retained)
    );
    writer.append(&complete)?; // Recoverable preflight failure above did not poison writer.
    writer.append(&complete)?;
    let owned = complete
        .typed::<FourVector>(&full_binding)?
        .map(|row| row.to_owned())
        .collect::<Vec<_>>();
    println!("explicit owned conversion: {owned:?}");
    println!(
        "incomplete owned-row mapping rejected before emission: {:?}",
        writer.append_rows::<IncompleteRows>(&owned, 1)
    );
    let chunks = writer.append_rows::<FourVector>(&owned, 1)?;
    println!(
        "owned rows accepted through external mapping: {} rows in {chunks} chunks",
        owned.len()
    );
    let mut row_failure_writer =
        Writer::new(Cursor::new(Vec::new()), FourVectorFactory.prepare(4)?)?;
    println!(
        "row mapping fails after first emitted chunk: {:?}",
        row_failure_writer.append_rows::<FailSecondRow>(&owned, 1)
    );
    println!(
        "next append after partial row call: {:?}",
        row_failure_writer.append(&complete)
    );
    let partial = row_failure_writer.abort();
    println!(
        "abort returns owned-row partial destination: {} toy bytes",
        partial.get_ref().len()
    );
    drop(owned); // No caller-row borrow is retained after append_rows returns.
    let finished = writer.finish().map_err(|error| error.cause)?;
    println!(
        "finished toy destination: {} accepted entries, {} bytes; starts with {:?}",
        finished.receipt.entries,
        finished.receipt.prototype_bytes,
        &finished.destination.get_ref()[..18]
    );
    let mut borrowed_destination = Cursor::new(Vec::new());
    let writer = Writer::new(&mut borrowed_destination, FourVectorFactory.prepare(4)?)?;
    let finished = writer.finish().map_err(|error| error.cause)?;
    println!(
        "exclusive borrowed target returned: {} toy bytes",
        finished.destination.get_ref().len()
    );
    let mut failed_writer = Writer::new(
        Cursor::new(Vec::new()),
        Box::new(FailingEncoder {
            schema: Schema::new(schema.fields[..4].to_vec()),
        }),
    )?;
    println!(
        "encoder failure after toy prefix: {:?}",
        failed_writer.append(&complete)
    );
    println!(
        "next append in Failed state: {:?}",
        failed_writer.append(&complete)
    );
    match failed_writer.finish() {
        Err(error) => println!(
            "failed finish returns partial destination: {} bytes, {:?}",
            error.destination.get_ref().len(),
            error.cause
        ),
        Ok(_) => println!("unexpected successful finish"),
    }

    let mut registry = Registry::new();
    registry.register(b"UserRecord", Box::new(UserStreamer))?;
    registry.register_encoder(b"UserRecord", Box::new(UserEncoderFactory))?;
    println!(
        "duplicate registration: {:?}",
        registry.register(b"UserRecord", Box::new(UserStreamer))
    );
    let registry = registry.freeze();
    for version in [1, 2] {
        let plan = registry.prepare(b"UserRecord", version)?;
        let mut payload = Vec::new();
        if version == 1 {
            payload.extend(7_i32.to_be_bytes());
            payload.extend(42_f64.to_be_bytes());
        } else {
            payload.extend(42_f64.to_be_bytes());
            payload.extend(7_i32.to_be_bytes());
        }
        let mut output = ArrayBuilder::new(plan.output_schema());
        plan.decode(&mut DecodeInput::new(&payload), &mut output)?;
        let (batch, handles) = output.finish()?;
        println!(
            "external custom version {version} -> common columns: id={:?}, energy={:?}",
            batch.i32(handles[0])?,
            batch.f64(handles[1])?
        );
        let mut custom_writer = Writer::new(
            Cursor::new(Vec::new()),
            registry.prepare_encoder(b"UserRecord", 2)?,
        )?;
        custom_writer.append(&batch)?;
        let finished = custom_writer.finish().map_err(|error| error.cause)?;
        println!(
            "external encoder writes target version 2 from source version {version}: {} toy bytes",
            finished.receipt.prototype_bytes
        );
    }
    println!(
        "custom-only unsupported version: {:?}",
        registry.prepare(b"UserRecord", 3).err()
    );
    println!(
        "readable version 1 does not grant encoding capability: {:?}",
        registry.prepare_encoder(b"UserRecord", 1).err()
    );
    println!(
        "\nFindings: external traits compile; borrowed views outlive temporary bindings; owned rows use an external checked mapping with chunking; real ROOT framing/budgets remain unproven."
    );
    Ok(())
}
