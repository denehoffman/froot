//! Dense matrices contain a counted base and an array. A symmetric matrix
//! streams just the base frame followed by the packed upper triangle.
use super::*;

trait Real: Word {
    const VECTOR: &'static [u8];
    const MATRIX: &'static [u8];
    const BASE: &'static [u8];
    const SYMMETRIC: &'static [u8];
    const EPSILON: Self;
}
macro_rules! real {
    ($ty:ty,$name:literal) => {
        impl Real for $ty {
            const VECTOR: &'static [u8] = concat!("TVectorT<", $name, ">").as_bytes();
            const MATRIX: &'static [u8] = concat!("TMatrixT<", $name, ">").as_bytes();
            const BASE: &'static [u8] = concat!("TMatrixTBase<", $name, ">").as_bytes();
            const SYMMETRIC: &'static [u8] = concat!("TMatrixTSym<", $name, ">").as_bytes();
            const EPSILON: Self = <$ty>::EPSILON;
        }
    };
}
real!(f32, "float");
real!(f64, "double");

pub type TVectorD = TVectorT<f64>;
pub type TVectorF = TVectorT<f32>;
pub type TMatrixD = TMatrixT<f64>;
pub type TMatrixF = TMatrixT<f32>;
pub type TMatrixDSym = TMatrixTSym<f64>;
pub type TMatrixFSym = TMatrixTSym<f32>;
pub type TMatrixTSym<T> = TMatrixT<T, true>;

/// A dense vector retaining its ROOT lower bound.
pub struct TVectorT<T> {
    pub object: TObject,
    pub lower_bound: i32,
    values: Values<T>,
}
impl<T> TVectorT<T> {
    pub fn new(values: impl Into<Vec<T>>) -> Self {
        Self {
            object: TObject::default(),
            lower_bound: 0,
            values: Values::Owned(values.into()),
        }
    }
    pub fn values(&self) -> &[T] {
        self.values.as_slice()
    }
    pub fn values_mut(&mut self) -> &mut [T] {
        self.values.as_mut_slice()
    }
}
impl<T: Real> Model for TVectorT<T> {
    const NAME: &'static [u8] = T::VECTOR;
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(4)?;
        let object = TObject::read(&mut b, input)?;
        let n = b.count()?;
        let lower_bound = b.u32()? as i32;
        if !valid_bound(lower_bound, n) {
            return Err(b.bad("vector bounds overflow"));
        }
        arrays::presence(&mut b, n)?;
        let values = read_words(&mut b, n, input)?;
        b.finish()?;
        Ok(Self {
            object,
            lower_bound,
            values,
        })
    }
    fn validate(&self) -> Result<(), Error> {
        self.object.validate()?;
        if !valid_bound(self.lower_bound, self.values().len()) {
            return Err(invalid("vector bounds overflow"));
        }
        Ok(())
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let frame = e.begin_frame(4)?;
        self.object.write(e)?;
        e.u32(self.values().len() as u32)?;
        e.u32(self.lower_bound as u32)?;
        e.u8(u8::from(!self.values().is_empty()))?;
        for &x in self.values() {
            x.encode(e)?;
        }
        e.end_frame(frame)
    }
}

fn valid_bound(lower: i32, n: usize) -> bool {
    i32::try_from(n).is_ok_and(|n| n == 0 || lower.checked_add(n - 1).is_some())
}

/// ROOT dense storage. Use [`TMatrixTSym`] for a packed upper triangle.
pub struct TMatrixT<T, const SYMMETRIC: bool = false> {
    pub object: TObject,
    rows: usize,
    cols: usize,
    pub lower_bounds: [i32; 2],
    pub tolerance: T,
    values: Values<T>,
}
impl<T, const S: bool> TMatrixT<T, S> {
    pub fn shape(&self) -> [usize; 2] {
        [self.rows, self.cols]
    }
    /// Row-major data. Symmetric matrices store the diagonal and upper triangle.
    pub fn values(&self) -> &[T] {
        self.values.as_slice()
    }
    pub fn values_mut(&mut self) -> &mut [T] {
        self.values.as_mut_slice()
    }
    /// Look up a zero-based position, independent of the stored lower bounds.
    pub fn get(&self, row: usize, col: usize) -> Option<&T> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        let index = if S {
            let (r, c) = (row.min(col), row.max(col));
            r * self.cols - r * (r + 1) / 2 + c
        } else {
            row * self.cols + col
        };
        self.values().get(index)
    }
    fn length(rows: usize, cols: usize) -> Option<usize> {
        let n = rows.checked_mul(cols)?;
        if rows > i32::MAX as usize
            || cols > i32::MAX as usize
            || n > i32::MAX as usize
            || (S && rows != cols)
        {
            return None;
        }
        Some(if S { (n + rows) / 2 } else { n })
    }
    fn bounds_valid(&self) -> bool {
        valid_bound(self.lower_bounds[0], self.rows)
            && valid_bound(self.lower_bounds[1], self.cols)
            && (!S || self.lower_bounds[0] == self.lower_bounds[1])
    }
}
#[allow(private_bounds)]
impl<T: Real> TMatrixT<T> {
    pub fn new(rows: usize, cols: usize, values: impl Into<Vec<T>>) -> Result<Self, Error> {
        Self::from_values(rows, cols, values.into())
    }
}
#[allow(private_bounds)]
impl<T: Real> TMatrixTSym<T> {
    pub fn from_upper_triangle(n: usize, values: impl Into<Vec<T>>) -> Result<Self, Error> {
        Self::from_values(n, n, values.into())
    }
}
#[allow(private_bounds)]
impl<T: Real, const S: bool> TMatrixT<T, S> {
    fn from_values(rows: usize, cols: usize, values: Vec<T>) -> Result<Self, Error> {
        if Self::length(rows, cols) != Some(values.len()) {
            return Err(invalid("matrix dimensions disagree with data length"));
        }
        Ok(Self {
            object: TObject::default(),
            rows,
            cols,
            lower_bounds: [0, 0],
            tolerance: T::EPSILON,
            values: Values::Owned(values),
        })
    }
}
impl<T: Real, const S: bool> Model for TMatrixT<T, S> {
    const NAME: &'static [u8] = if S { T::SYMMETRIC } else { T::MATRIX };
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut outer = if S { None } else { Some(w.frame(4)?) };
        let body = outer.as_mut().unwrap_or(w);
        let mut base = body.frame(5)?;
        let object = TObject::read(&mut base, input)?;
        let rows = base.count()?;
        let cols = base.count()?;
        let lower_bounds = [base.u32()? as i32, base.u32()? as i32];
        let n = Self::length(rows, cols).ok_or_else(|| base.bad("invalid matrix dimensions"))?;
        if base.count()? != rows * cols || base.count()? != 0 {
            return Err(base.bad("inconsistent dense matrix extent"));
        }
        let tolerance = T::decode(base.take(size_of::<T>())?);
        base.finish()?;
        if !S {
            arrays::presence(body, n)?;
        }
        let values = read_words(body, n, input)?;
        let value = Self {
            object,
            rows,
            cols,
            lower_bounds,
            tolerance,
            values,
        };
        if !value.bounds_valid() {
            return Err(body.bad("invalid matrix bounds"));
        }
        if let Some(outer) = outer {
            outer.finish()?;
        }
        Ok(value)
    }
    fn visit(&self, visit: &mut Visit<'_>) -> Result<(), Error> {
        visit(dictionary(T::BASE))?;
        if !S {
            visit(dictionary(T::MATRIX))?;
        }
        Ok(())
    }
    fn validate(&self) -> Result<(), Error> {
        self.object.validate()?;
        if !self.bounds_valid() {
            return Err(invalid("invalid matrix bounds"));
        }
        Ok(())
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let outer = if S { None } else { Some(e.begin_frame(4)?) };
        let base = e.begin_frame(5)?;
        self.object.write(e)?;
        e.u32(self.rows as u32)?;
        e.u32(self.cols as u32)?;
        for lower in self.lower_bounds {
            e.u32(lower as u32)?;
        }
        e.u32((self.rows * self.cols) as u32)?;
        e.u32(0)?;
        self.tolerance.encode(e)?;
        e.end_frame(base)?;
        if !S {
            e.u8(u8::from(!self.values().is_empty()))?;
        }
        for &x in self.values() {
            x.encode(e)?;
        }
        if let Some(outer) = outer {
            e.end_frame(outer)?;
        }
        Ok(())
    }
}
