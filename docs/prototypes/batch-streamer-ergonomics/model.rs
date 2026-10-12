//! THROWAWAY interface prototype. Synthetic columns and toy bytes, never ROOT I/O.
use std::{
    fmt,
    io::{Seek, Write},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub enum Error {
    Missing(Vec<Vec<u8>>),
    ForeignHandle,
    Type,
    Bounds,
    Unsupported(u16),
    Conflict,
    Io(std::io::Error),
    Failed,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
static IDS: AtomicU64 = AtomicU64::new(1);
fn identity() -> u64 {
    IDS.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    I32,
    F64,
}
#[derive(Clone, Debug)]
pub struct Field {
    pub path: Vec<Vec<u8>>,
    pub kind: Kind,
}
impl Field {
    pub fn new(path: &[&[u8]], kind: Kind) -> Self {
        Self {
            path: path.iter().map(|x| x.to_vec()).collect(),
            kind,
        }
    }
}
#[derive(Debug)]
pub struct Schema {
    id: u64,
    pub fields: Vec<Field>,
}
impl Schema {
    pub fn new(fields: Vec<Field>) -> Self {
        Self {
            id: identity(),
            fields,
        }
    }
    pub fn field(&self, path: &[&[u8]]) -> Result<FieldKey> {
        let path: Vec<Vec<u8>> = path.iter().map(|x| x.to_vec()).collect();
        self.fields
            .iter()
            .position(|f| f.path == path)
            .map(|node| FieldKey {
                schema: self.id,
                node,
            })
            .ok_or(Error::Missing(path))
    }
    pub fn kind(&self, key: FieldKey) -> Result<Kind> {
        if key.schema != self.id {
            return Err(Error::ForeignHandle);
        }
        Ok(self.fields.get(key.node).ok_or(Error::Bounds)?.kind)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct FieldKey {
    schema: u64,
    node: usize,
}
#[derive(Clone, Copy, Debug)]
pub struct BoundField {
    plan: u64,
    key: FieldKey,
}
pub struct Projection {
    id: u64,
    schema: Arc<Schema>,
    nodes: Vec<usize>,
}
impl Projection {
    pub fn new(schema: Arc<Schema>) -> Self {
        Self {
            id: identity(),
            schema,
            nodes: vec![],
        }
    }
    pub fn select(&mut self, key: FieldKey) -> Result<BoundField> {
        if key.schema != self.schema.id {
            return Err(Error::ForeignHandle);
        }
        if !self.nodes.contains(&key.node) {
            self.nodes.push(key.node);
        }
        Ok(BoundField { plan: self.id, key })
    }
    pub fn prepare(self) -> Plan {
        Plan {
            id: self.id,
            schema: self.schema,
            nodes: self.nodes,
        }
    }
}
pub struct Plan {
    id: u64,
    schema: Arc<Schema>,
    nodes: Vec<usize>,
}
#[derive(Clone, Debug)]
pub enum Column {
    I32(Arc<[i32]>),
    F64(Arc<[f64]>),
}
impl Column {
    fn kind(&self) -> Kind {
        match self {
            Self::I32(_) => Kind::I32,
            Self::F64(_) => Kind::F64,
        }
    }
    fn len(&self) -> usize {
        match self {
            Self::I32(x) => x.len(),
            Self::F64(x) => x.len(),
        }
    }
}
#[derive(Clone)]
pub struct Batch {
    plan: u64,
    schema: Arc<Schema>,
    columns: Vec<Option<Column>>,
    pub first_entry: u64,
    rows: usize,
}
impl Batch {
    pub fn rows(&self) -> usize {
        self.rows
    }
    fn column(&self, field: BoundField) -> Result<&Column> {
        if field.plan != self.plan || field.key.schema != self.schema.id {
            return Err(Error::ForeignHandle);
        }
        self.columns[field.key.node]
            .as_ref()
            .ok_or_else(|| Error::Missing(self.schema.fields[field.key.node].path.clone()))
    }
    pub fn f64(&self, field: BoundField) -> Result<&[f64]> {
        match self.column(field)? {
            Column::F64(x) => Ok(x),
            _ => Err(Error::Type),
        }
    }
    pub fn i32(&self, field: BoundField) -> Result<&[i32]> {
        match self.column(field)? {
            Column::I32(x) => Ok(x),
            _ => Err(Error::Type),
        }
    }
    pub fn available_paths(&self) -> Vec<&[Vec<u8>]> {
        self.columns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.as_ref().map(|_| self.schema.fields[i].path.as_slice()))
            .collect()
    }
    fn matching_column(&self, field: &Field) -> Result<&Column> {
        let node = self
            .schema
            .fields
            .iter()
            .position(|f| f.path == field.path && f.kind == field.kind)
            .ok_or_else(|| Error::Missing(field.path.clone()))?;
        self.columns[node]
            .as_ref()
            .ok_or_else(|| Error::Missing(field.path.clone()))
    }
}
impl Plan {
    pub fn synthetic_batch(
        &self,
        first_entry: u64,
        rows: usize,
        input: Vec<Column>,
    ) -> Result<Batch> {
        if input.len() != self.schema.fields.len() {
            return Err(Error::Bounds);
        }
        let mut columns = vec![None; input.len()];
        for (node, column) in input.into_iter().enumerate() {
            if column.kind() != self.schema.fields[node].kind || column.len() != rows {
                return Err(Error::Type);
            }
            if self.nodes.contains(&node) {
                columns[node] = Some(column);
            }
        }
        Ok(Batch {
            plan: self.id,
            schema: self.schema.clone(),
            columns,
            first_entry,
            rows,
        })
    }
}

pub trait EventMapping {
    type Binding;
    type Columns<'batch>;
    type View<'batch>;
    fn bind(schema: &Schema, projection: &mut Projection) -> Result<Self::Binding>;
    fn bind_batch<'batch>(
        binding: &Self::Binding,
        batch: &'batch Batch,
    ) -> Result<Self::Columns<'batch>>;
    fn view<'batch>(columns: &Self::Columns<'batch>, row: usize) -> Self::View<'batch>;
}
pub struct Rows<'batch, M: EventMapping> {
    columns: M::Columns<'batch>,
    next: usize,
    len: usize,
}
impl Batch {
    pub fn typed<'batch, M: EventMapping>(
        &'batch self,
        binding: &M::Binding,
    ) -> Result<Rows<'batch, M>> {
        Ok(Rows {
            columns: M::bind_batch(binding, self)?,
            next: 0,
            len: self.rows,
        })
    }
}
impl<'batch, M: EventMapping> Iterator for Rows<'batch, M> {
    type Item = M::View<'batch>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.next == self.len {
            return None;
        }
        let row = self.next;
        self.next += 1;
        Some(M::view(&self.columns, row))
    }
}

// The toy custom body has no ROOT envelope, reference maps, or decompression.
pub struct DecodeInput<'a> {
    bytes: &'a [u8],
    cursor: usize,
}
impl<'a> DecodeInput<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, cursor: 0 }
    }
    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let end = self.cursor.checked_add(N).ok_or(Error::Bounds)?;
        let bytes = self.bytes.get(self.cursor..end).ok_or(Error::Bounds)?;
        self.cursor = end;
        Ok(bytes.try_into().map_err(|_| Error::Bounds)?)
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.take()?))
    }
    pub fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_be_bytes(self.take()?))
    }
    pub fn complete(&self) -> Result<()> {
        if self.cursor == self.bytes.len() {
            Ok(())
        } else {
            Err(Error::Bounds)
        }
    }
}
pub struct ArrayBuilder {
    pub columns: Vec<Column>,
    schema: Arc<Schema>,
}
impl ArrayBuilder {
    pub fn new(schema: Arc<Schema>) -> Self {
        Self {
            columns: vec![],
            schema,
        }
    }
    pub fn finish(self) -> Result<(Batch, Vec<BoundField>)> {
        let mut projection = Projection::new(self.schema.clone());
        let handles = (0..self.schema.fields.len())
            .map(|node| {
                projection.select(FieldKey {
                    schema: self.schema.id,
                    node,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let rows = self.columns.first().map(Column::len).unwrap_or(0);
        Ok((
            projection
                .prepare()
                .synthetic_batch(0, rows, self.columns)?,
            handles,
        ))
    }
}
pub trait DecoderFactory {
    fn prepare(&self, version: u16) -> Result<Box<dyn DecodePlan>>;
}
pub trait DecodePlan {
    fn output_schema(&self) -> Arc<Schema>;
    fn decode(&self, input: &mut DecodeInput<'_>, output: &mut ArrayBuilder) -> Result<()>;
}
pub struct Registry {
    entries: Vec<(Vec<u8>, Box<dyn DecoderFactory>)>,
    encoders: Vec<(Vec<u8>, Box<dyn EncoderFactory>)>,
}
impl Registry {
    pub fn new() -> Self {
        Self {
            entries: vec![],
            encoders: vec![],
        }
    }
    pub fn register(&mut self, family: &[u8], factory: Box<dyn DecoderFactory>) -> Result<()> {
        if self.entries.iter().any(|(name, _)| name == family) {
            return Err(Error::Conflict);
        }
        self.entries.push((family.to_vec(), factory));
        Ok(())
    }
    pub fn register_encoder(
        &mut self,
        family: &[u8],
        factory: Box<dyn EncoderFactory>,
    ) -> Result<()> {
        if self.encoders.iter().any(|(name, _)| name == family) {
            return Err(Error::Conflict);
        }
        self.encoders.push((family.to_vec(), factory));
        Ok(())
    }
    pub fn freeze(self) -> FrozenRegistry {
        FrozenRegistry {
            decoders: self.entries,
            encoders: self.encoders,
        }
    }
}
pub struct FrozenRegistry {
    decoders: Vec<(Vec<u8>, Box<dyn DecoderFactory>)>,
    encoders: Vec<(Vec<u8>, Box<dyn EncoderFactory>)>,
}
impl FrozenRegistry {
    pub fn prepare(&self, family: &[u8], version: u16) -> Result<Box<dyn DecodePlan>> {
        self.decoders
            .iter()
            .find(|(name, _)| name == family)
            .ok_or(Error::Unsupported(version))?
            .1
            .prepare(version)
    }
    pub fn prepare_encoder(&self, family: &[u8], version: u16) -> Result<Box<dyn EncodePlan>> {
        self.encoders
            .iter()
            .find(|(name, _)| name == family)
            .ok_or(Error::Unsupported(version))?
            .1
            .prepare(version)
    }
}
pub struct ArrayView<'a> {
    batch: &'a Batch,
    target: &'a Schema,
}
impl<'a> ArrayView<'a> {
    fn bind(batch: &'a Batch, target: &'a Schema) -> Result<Self> {
        for field in &target.fields {
            batch.matching_column(field)?;
        }
        Ok(Self { batch, target })
    }
    pub fn rows(&self) -> usize {
        self.batch.rows
    }
    pub fn f64(&self, node: usize) -> Result<&[f64]> {
        match self
            .batch
            .matching_column(self.target.fields.get(node).ok_or(Error::Bounds)?)?
        {
            Column::F64(x) => Ok(x),
            _ => Err(Error::Type),
        }
    }
    pub fn i32(&self, node: usize) -> Result<&[i32]> {
        match self
            .batch
            .matching_column(self.target.fields.get(node).ok_or(Error::Bounds)?)?
        {
            Column::I32(x) => Ok(x),
            _ => Err(Error::Type),
        }
    }
}
pub trait EncoderFactory {
    fn prepare(&self, version: u16) -> Result<Box<dyn EncodePlan>>;
}
pub trait EncodePlan {
    fn input_schema(&self) -> &Schema;
    fn target(&self) -> (&[u8], u16);
    fn encode(&self, input: &ArrayView<'_>, output: &mut dyn Write) -> Result<()>;
}

// External row mappings supply logical values; the encoder still owns wire order.
pub trait WriteMapping {
    type Row;
    type Binding;
    fn bind_target(target: &Schema) -> Result<Self::Binding>;
    fn append_row(
        binding: &Self::Binding,
        row: &Self::Row,
        output: &mut RowBuilder<'_>,
    ) -> Result<()>;
}
#[derive(Clone, Copy)]
enum Scalar {
    I32(i32),
    F64(f64),
}
pub struct RowBuilder<'target> {
    target: &'target Schema,
    values: Vec<Option<Scalar>>,
}
impl<'target> RowBuilder<'target> {
    fn new(target: &'target Schema) -> Self {
        Self {
            target,
            values: vec![None; target.fields.len()],
        }
    }
    fn reset(&mut self) {
        self.values.fill(None);
    }
    fn put(&mut self, field: FieldKey, value: Scalar, kind: Kind) -> Result<()> {
        if self.target.kind(field)? != kind {
            return Err(Error::Type);
        }
        let slot = self.values.get_mut(field.node).ok_or(Error::Bounds)?;
        if slot.is_some() {
            return Err(Error::Conflict);
        }
        *slot = Some(value);
        Ok(())
    }
    pub fn i32(&mut self, field: FieldKey, value: i32) -> Result<()> {
        self.put(field, Scalar::I32(value), Kind::I32)
    }
    pub fn f64(&mut self, field: FieldKey, value: f64) -> Result<()> {
        self.put(field, Scalar::F64(value), Kind::F64)
    }
    fn push_into(&self, columns: &mut [MutableColumn]) -> Result<()> {
        // No implicit default: validate completeness before appending this row.
        for (field, value) in self.target.fields.iter().zip(&self.values) {
            if value.is_none() {
                return Err(Error::Missing(field.path.clone()));
            }
        }
        for (column, value) in columns.iter_mut().zip(&self.values) {
            match (column, value) {
                (MutableColumn::I32(dst), Some(Scalar::I32(value))) => dst.push(*value),
                (MutableColumn::F64(dst), Some(Scalar::F64(value))) => dst.push(*value),
                _ => return Err(Error::Type),
            }
        }
        Ok(())
    }
}
enum MutableColumn {
    I32(Vec<i32>),
    F64(Vec<f64>),
}
impl MutableColumn {
    fn new(kind: Kind) -> Self {
        match kind {
            Kind::I32 => Self::I32(vec![]),
            Kind::F64 => Self::F64(vec![]),
        }
    }
    fn finish(self) -> Column {
        match self {
            Self::I32(x) => Column::I32(x.into()),
            Self::F64(x) => Column::F64(x.into()),
        }
    }
}
pub struct Receipt {
    pub entries: u64,
    pub prototype_bytes: u64,
}
pub struct Finished<W> {
    pub destination: W,
    pub receipt: Receipt,
}
pub struct FinishError<W> {
    pub destination: W,
    pub cause: Error,
}
pub struct Writer<W: Write + Seek> {
    target: Option<W>,
    encoder: Box<dyn EncodePlan>,
    entries: u64,
    failed: bool,
}
impl<W: Write + Seek> Writer<W> {
    pub fn new(mut target: W, encoder: Box<dyn EncodePlan>) -> Result<Self> {
        if target.seek(std::io::SeekFrom::End(0))? != 0 {
            return Err(Error::Bounds);
        }
        target.seek(std::io::SeekFrom::Start(0))?;
        target.write_all(b"PROTOTYPE-NOT-ROOT\0")?;
        Ok(Self {
            target: Some(target),
            encoder,
            entries: 0,
            failed: false,
        })
    }
    pub fn append(&mut self, batch: &Batch) -> Result<()> {
        if self.failed {
            return Err(Error::Failed);
        }
        // Preflight leaves state/output unchanged when required columns are absent.
        let input = ArrayView::bind(batch, self.encoder.input_schema())?;
        let result = self
            .encoder
            .encode(&input, self.target.as_mut().ok_or(Error::Failed)?);
        if let Err(error) = result {
            self.failed = true;
            return Err(error);
        }
        self.entries += batch.rows as u64;
        Ok(())
    }
    // chunk_rows and the returned chunk count expose this demonstration's work.
    // A production implementation must also admit byte growth through its budget.
    pub fn append_rows<M: WriteMapping>(
        &mut self,
        rows: &[M::Row],
        chunk_rows: usize,
    ) -> Result<usize> {
        if self.failed {
            return Err(Error::Failed);
        }
        if chunk_rows == 0 {
            return Err(Error::Bounds);
        }
        let binding = M::bind_target(self.encoder.input_schema())?;
        let before = self.entries;
        let result = (|| {
            let mut chunks = 0;
            for chunk in rows.chunks(chunk_rows) {
                let batch = {
                    let target = self.encoder.input_schema();
                    let mut output = RowBuilder::new(target);
                    let mut columns: Vec<_> = target
                        .fields
                        .iter()
                        .map(|f| MutableColumn::new(f.kind))
                        .collect();
                    for row in chunk {
                        output.reset();
                        M::append_row(&binding, row, &mut output)?;
                        output.push_into(&mut columns)?;
                    }
                    let mut builder =
                        ArrayBuilder::new(Arc::new(Schema::new(target.fields.clone())));
                    builder.columns = columns.into_iter().map(MutableColumn::finish).collect();
                    builder.finish()?.0
                };
                self.append(&batch)?;
                chunks += 1;
            }
            Ok(chunks)
        })();
        if result.is_err() && self.entries != before {
            self.failed = true;
        }
        result
    }
    pub fn finish(mut self) -> std::result::Result<Finished<W>, FinishError<W>> {
        let mut destination = self.target.take().expect("owned prototype target");
        let result = if self.failed {
            Err(Error::Failed)
        } else {
            destination
                .write_all(b"END-PROTOTYPE")
                .and_then(|_| destination.flush())
                .and_then(|_| destination.stream_position())
                .map_err(Error::from)
        };
        match result {
            Ok(prototype_bytes) => Ok(Finished {
                destination,
                receipt: Receipt {
                    entries: self.entries,
                    prototype_bytes,
                },
            }),
            Err(cause) => Err(FinishError { destination, cause }),
        }
    }
    pub fn abort(mut self) -> W {
        self.target.take().expect("owned prototype target")
    }
}
impl<W: Write + Seek> Drop for Writer<W> {
    fn drop(&mut self) { /* no finalization */
    }
}
