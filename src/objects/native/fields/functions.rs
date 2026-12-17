//! Persisted fits and expressions. Loading a formula never evaluates it.
use super::*;
/// Formula text, parameter values and ROOT parameter ordering.
pub struct TFormula {
    named: Name,
    parameters: Numbers<f64>,
    parameters_set: u8,
    indices: Values<Option<(TString, i32)>>,
    expression: TString,
    pub dimensions: i32,
    pub number: i32,
    parts: Parts,
    vectorized: u8,
}
impl TFormula {
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    pub fn expression(&self) -> &[u8] {
        self.expression.as_bytes()
    }
    pub fn parameters(&self) -> &[f64] {
        self.parameters.0.as_slice()
    }
    pub fn parameter_indices(&self) -> impl Iterator<Item = (&[u8], i32)> {
        self.indices
            .as_slice()
            .iter()
            .flatten()
            .map(|(name, index)| (name.as_bytes(), *index))
    }
}
impl Model for TFormula {
    const NAME: &'static [u8] = b"TFormula";
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let (version, mut b) = w.frame_any()?;
        if !matches!(version, 12..=14) {
            return Err(b.unsupported("TFormula version"));
        }
        let named = Name::read(&mut b, &input.budget)?;
        let parameters = Numbers::load(&mut b, input)?;
        let parameters_set = b.u8()?;
        let (mut map, n) = vector(&mut b, 5)?;
        let mut indices = BudgetArray::empty_slots(&input.budget, n)?;
        for pair in indices.as_mut_slice() {
            *pair = Some((TString::read(&mut map, input)?, map.u32()? as i32));
        }
        map.finish()?;
        let expression = TString::read(&mut b, input)?;
        let dimensions = b.u32()? as i32;
        let number = if version == 14 { b.u32()? as i32 } else { 0 };
        let parts = Parts::load(&mut b, input)?;
        let vectorized = b.u8()?;
        b.finish()?;
        Ok(Self {
            named,
            parameters,
            parameters_set,
            indices: Values::Loaded(indices),
            expression,
            dimensions,
            number,
            parts,
            vectorized,
        })
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let at = e.begin_frame(14)?;
        self.named.write(e)?;
        self.parameters.store(e)?;
        e.u8(self.parameters_set)?;
        let map = e.begin_frame(10)?;
        e.u32(self.indices.as_slice().len() as u32)?;
        for (name, index) in self.parameter_indices() {
            e.string(name)?;
            index.encode(e)?;
        }
        e.end_frame(map)?;
        self.expression.write(e)?;
        self.dimensions.encode(e)?;
        self.number.encode(e)?;
        self.parts.store(e)?;
        e.u8(self.vectorized)?;
        e.end_frame(at)
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        v(dictionary(Self::NAME))?;
        self.parts.dictionaries(v)
    }
}

model!(TF1Parameters, 1, { parameters: Numbers<f64>, names: Strings });
impl TF1Parameters {
    pub fn values(&self) -> &[f64] {
        self.parameters.0.as_slice()
    }
    pub fn names(&self) -> impl Iterator<Item = &[u8]> {
        self.names.names()
    }
}

model!(TF1, 12|11|10, {
    named: Name,
    pub line: TAttLine,
    pub fill: TAttFill,
    pub marker: TAttMarker,
    pub xmin: f64,
    pub xmax: f64,
    pub parameter_count: i32,
    pub dimensions: i32,
    pub plot_points: i32,
    pub function_type: i32,
    pub fit_points: i32,
    pub degrees_of_freedom: i32,
    pub chi_square: f64,
    pub minimum: f64,
    pub maximum: f64,
    errors: Numbers<f64>,
    lower: Numbers<f64>,
    upper: Numbers<f64>,
    saved: Numbers<f64>,
    pub normalized: bool,
    pub normalization_integral: f64,
    formula: Object<Member<TFormula>>,
    parameters: Object<TF1Parameters>,
    composition: Part,
});
impl TF1 {
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.named.title.as_slice()
    }
    pub fn formula(&self) -> Option<&TFormula> {
        self.formula.0.as_deref()
    }
    pub fn parameters(&self) -> Option<&TF1Parameters> {
        self.parameters.0.as_ref()
    }
    pub fn parameter_errors(&self) -> &[f64] {
        self.errors.0.as_slice()
    }
    pub fn parameter_limits(&self) -> (&[f64], &[f64]) {
        (self.lower.0.as_slice(), self.upper.0.as_slice())
    }
    pub fn saved_values(&self) -> &[f64] {
        self.saved.0.as_slice()
    }
    pub fn composition(&self) -> Option<&CollectionValue> {
        self.composition.0.as_ref()
    }
}

model!(TF1AbsComposition, 1, { pub object: TObject });
model!(TF1Convolution, 1, {
    base: TF1AbsComposition,
    first: Object<Member<TF1>>,
    second: Object<Member<TF1>>,
    first_params: Numbers<f64>,
    second_params: Numbers<f64>,
    names: Strings,
    pub xmin: f64,
    pub xmax: f64,
    pub first_count: i32,
    pub second_count: i32,
    pub constant_index: i32,
    pub points: i32,
    pub fft: bool,
});
impl TF1Convolution {
    pub fn first(&self) -> Option<&TF1> {
        self.first.0.as_deref()
    }
    pub fn second(&self) -> Option<&TF1> {
        self.second.0.as_deref()
    }
    pub fn parameter_names(&self) -> impl Iterator<Item = &[u8]> {
        self.names.names()
    }
}

model!(TF1NormSum, 1, {
    base: TF1AbsComposition,
    pub function_count: u32,
    pub scale: f64,
    pub xmin: f64,
    pub xmax: f64,
    functions: Parts,
    coefficients: Numbers<f64>,
    constant_indices: Numbers<i32>,
    names: Strings,
});
impl TF1NormSum {
    pub fn functions(&self) -> impl Iterator<Item = Option<&CollectionValue>> {
        self.functions
            .0
            .as_slice()
            .iter()
            .flatten()
            .map(|part| part.0.as_ref())
    }
    pub fn coefficients(&self) -> &[f64] {
        self.coefficients.0.as_slice()
    }
    pub fn constant_indices(&self) -> &[i32] {
        self.constant_indices.0.as_slice()
    }
    pub fn parameter_names(&self) -> impl Iterator<Item = &[u8]> {
        self.names.names()
    }
}
