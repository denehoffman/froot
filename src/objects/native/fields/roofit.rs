//! RooFit snapshots of real-valued parameters. A live model may also have
//! links to servers, client expressions, and custom integration settings.
//! Reject those before trying to interpret them as standalone parameters.
use super::*;

empty_class!(RooPrintable, 1);
empty_class!(RooDirItem, 1);
empty_class!(RooAbsLValue, 1);

model!(RooAbsBinning, 2 [custom], { named: Name, printable: RooPrintable });
model!(RooUniformBinning, 1, {
    base: RooAbsBinning, pub low: f64, pub high: f64, pub bins: i32, pub width: f64
});

impl RooUniformBinning {
    pub fn name(&self) -> &[u8] {
        self.base.named.name.as_slice()
    }
}

// ROOT streams the two columns of a collection of pairs separately. Each
// string column has its own frame, even when a pair has two string members.
trait Column: Field {
    const PAIR_CHECKSUM: u32;
    const FRAMED: bool;
}
impl Column for i32 {
    const PAIR_CHECKSUM: u32 = 0x3a5a6572;
    const FRAMED: bool = false;
}
impl Column for TString {
    const PAIR_CHECKSUM: u32 = 0x4fd9d742;
    const FRAMED: bool = true;
}
struct Pairs<T> {
    names: Values<Option<TString>>,
    values: Values<Option<T>>,
}

fn read_column<T: Column>(
    w: &mut Wire<'_>,
    input: &mut Input,
    n: usize,
) -> Result<Values<Option<T>>, Error> {
    let mut frame = if T::FRAMED && n != 0 {
        Some(w.frame(10)?)
    } else {
        None
    };
    let body = frame.as_mut().unwrap_or(w);
    let mut data = BudgetArray::empty_slots(&input.budget, n)?;
    for item in data.as_mut_slice() {
        *item = Some(T::load(body, input)?);
    }
    if let Some(frame) = frame {
        frame.finish()?;
    }
    Ok(Values::Loaded(data))
}

fn write_column<T: Column, W: Write + Seek>(
    data: &[Option<T>],
    e: &mut Encoder<'_, W>,
) -> io::Result<()> {
    let frame = (T::FRAMED && !data.is_empty())
        .then(|| e.begin_frame(10))
        .transpose()?;
    for value in data.iter().flatten() {
        value.store(e)?;
    }
    if let Some(frame) = frame {
        e.end_frame(frame)?;
    }
    Ok(())
}

fn pair_count(w: &mut Wire<'_>, checksum: u32) -> Result<usize, Error> {
    if w.u16()? != 0 || w.u32()? != checksum {
        return Err(w.unsupported("RooFit pair layout"));
    }
    let n = w.count()?;
    if n > w.remaining() / 2 {
        return Err(w.bad("truncated RooFit pairs"));
    }
    Ok(n)
}

impl<T: Column> Field for Pairs<T> {
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut body = w.frame(0x400a)?;
        let n = pair_count(&mut body, T::PAIR_CHECKSUM)?;
        let names = read_column(&mut body, input, n)?;
        let values = read_column(&mut body, input, n)?;
        body.finish()?;
        Ok(Self { names, values })
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let at = e.begin_frame(0x400a)?;
        e.u16(0)?;
        e.u32(T::PAIR_CHECKSUM)?;
        e.u32(self.names.as_slice().len() as u32)?;
        write_column(self.names.as_slice(), e)?;
        write_column(self.values.as_slice(), e)?;
        e.end_frame(at)
    }
}
impl<T> Pairs<T> {
    fn iter(&self) -> impl Iterator<Item = (&[u8], &T)> {
        self.names
            .as_slice()
            .iter()
            .flatten()
            .map(TString::as_bytes)
            .zip(self.values.as_slice().iter().flatten())
    }
}

struct EmptyLinks;
impl Field for EmptyLinks {
    fn load(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        let mut body = w.frame(3)?;
        for _ in 0..2 {
            let (items, n) = vector(&mut body, 4)?;
            if n != 0 {
                return Err(items.unsupported("linked RooFit expression"));
            }
            items.finish()?;
        }
        body.finish()?;
        Ok(Self)
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let start = e.begin_frame(3)?;
        for _ in 0..2 {
            crate::objects::plots::write_frame(e, 10, &[0; 4])?;
        }
        e.end_frame(start)
    }
    fn dictionaries(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        v(dictionary(b"RooSTLRefCountList<RooAbsArg>"))
    }
}

struct DefaultIntegrator;
impl Field for DefaultIntegrator {
    fn load(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        if w.u32()? != 0 {
            return Err(w.unsupported("custom RooFit integrator"));
        }
        Ok(Self)
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        e.u32(0)
    }
}

struct NoAlternateBinning;
impl Field for NoAlternateBinning {
    fn load(w: &mut Wire<'_>, _: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(0x400a)?;
        if pair_count(&mut b, 0x0b5fb752)? != 0 {
            return Err(b.unsupported("RooFit alternate binning"));
        }
        b.finish()?;
        Ok(Self)
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let frame = e.begin_frame(0x400a)?;
        e.u16(0)?;
        e.u32(0x0b5fb752)?;
        e.u32(0)?;
        e.end_frame(frame)
    }
}

model!(RooRefArray, 1 [custom], { references: TRefArray });
model!(RooAbsArg, 9, {
    named: Name, printable: RooPrintable, servers: EmptyLinks, clients: EmptyLinks,
    shape_clients: EmptyLinks, value_clients: EmptyLinks, proxies: RooRefArray,
    attributes: Strings, strings: Pairs<TString>, value_dirty: bool, shape_dirty: bool,
    operation_mode: i32, fast: bool
});
model!(RooAbsReal, 3, {
    arg: RooAbsArg, plot_min: f64, plot_max: f64, plot_bins: i32, value: f64,
    unit: TString, label: TString, force_numeric: bool, integrator: DefaultIntegrator
});
model!(RooAbsRealLValue, 1, { real: RooAbsReal, lvalue: RooAbsLValue });
model!(RooSharedProperties, 1, { object: TObject, uuid: TUUID });
model!(RooRealVarSharedProperties, 2, { base: RooSharedProperties, alternate: NoAlternateBinning });
model!(RooRealVar, 10 [custom], {
    base: RooAbsRealLValue, pub error: f64, pub asymmetric_low: f64, pub asymmetric_high: f64,
    binning: Object<RooUniformBinning>, properties: RooRealVarSharedProperties
});
impl RooRealVar {
    pub fn name(&self) -> &[u8] {
        self.base.real.arg.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.base.real.arg.named.title.as_slice()
    }
    pub fn value(&self) -> f64 {
        self.base.real.value
    }
    pub fn unit(&self) -> &[u8] {
        self.base.real.unit.as_bytes()
    }
    pub fn label(&self) -> &[u8] {
        self.base.real.label.as_bytes()
    }
    pub fn plot_range(&self) -> (f64, f64, i32) {
        let r = &self.base.real;
        (r.plot_min, r.plot_max, r.plot_bins)
    }
    pub fn binning(&self) -> Option<&RooUniformBinning> {
        self.binning.0.as_ref()
    }
    pub fn attributes(&self) -> impl Iterator<Item = &[u8]> {
        self.base.real.arg.attributes.names()
    }
    pub fn string_attributes(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.base
            .real
            .arg
            .strings
            .iter()
            .map(|(k, v)| (k, v.as_bytes()))
    }
}

struct Arguments(Values<Option<RooRealVar>>);
impl Field for Arguments {
    fn load(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let (mut body, n) = vector(w, 4)?;
        let mut data = BudgetArray::empty_slots(&input.budget, n)?;
        for item in data.as_mut_slice() {
            *item = Some(
                compound::load_pointer(&mut body, input)?
                    .ok_or_else(|| body.bad("null fit parameter"))?,
            );
        }
        body.finish()?;
        Ok(Self(Values::Loaded(data)))
    }
    fn store<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let start = e.begin_frame(10)?;
        e.u32(self.0.as_slice().len() as u32)?;
        for parameter in self.0.as_slice() {
            compound::pointer(parameter, e)?;
        }
        e.end_frame(start)
    }
    fn dictionaries(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        for parameter in self.0.as_slice().iter().flatten() {
            parameter.visit(v)?;
        }
        Ok(())
    }
}

model!(RooAbsCollection, 3, {
    object: TObject, printable: RooPrintable, values: Arguments,
    owned: bool, name: TString, all_real: bool
});
model!(RooArgList, 1, { base: RooAbsCollection });
impl RooArgList {
    pub fn name(&self) -> &[u8] {
        self.base.name.as_bytes()
    }
    pub fn len(&self) -> usize {
        self.base.values.0.as_slice().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn iter(&self) -> impl Iterator<Item = &RooRealVar> {
        self.base.values.0.as_slice().iter().flatten()
    }
    pub fn get(&self, name: impl AsRef<[u8]>) -> Option<&RooRealVar> {
        self.iter().find(|p| p.name() == name.as_ref())
    }
}

model!(RooFitResult, 5, {
    named: Name, printable: RooPrintable, directory: RooDirItem,
    pub status: i32, pub covariance_quality: i32, pub invalid_nll_count: i32,
    pub min_nll: f64, pub edm: f64, constant: Object<RooArgList>, initial: Object<RooArgList>,
    final_values: Object<RooArgList>, correlation: Object<TMatrixDSym>,
    covariance: Object<TMatrixDSym>, global: Object<TVectorD>, history: Pairs<i32>
});

impl RooFitResult {
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.named.title.as_slice()
    }
    pub fn constant_parameters(&self) -> Option<&RooArgList> {
        self.constant.0.as_ref()
    }
    pub fn initial_parameters(&self) -> Option<&RooArgList> {
        self.initial.0.as_ref()
    }
    pub fn final_parameters(&self) -> Option<&RooArgList> {
        self.final_values.0.as_ref()
    }
    pub fn correlation_matrix(&self) -> Option<&TMatrixDSym> {
        self.correlation.0.as_ref()
    }
    pub fn covariance_matrix(&self) -> Option<&TMatrixDSym> {
        self.covariance.0.as_ref()
    }
    pub fn global_correlations(&self) -> Option<&[f64]> {
        self.global.0.as_ref().map(TVectorD::values)
    }
    pub fn status_history(&self) -> impl Iterator<Item = (&[u8], i32)> {
        self.history.iter().map(|(name, status)| (name, *status))
    }
}
