//! ROOT writes the Y uncertainties as two vectors of arrays. Drawing
//! attributes can be stored either per object or one member at a time.
use super::*;

pub struct TGraphMultiErrors {
    graph: Member<TGraph>,
    pub sum_errors_mode: i32,
    x_low: Values<f64>,
    x_high: Values<f64>,
    y_low: Values<Option<TArrayD>>,
    y_high: Values<Option<TArrayD>>,
    fills: Values<TAttFill>,
    lines: Values<TAttLine>,
}

impl TGraphMultiErrors {
    pub fn new(
        graph: TGraph,
        x_low: Vec<f64>,
        x_high: Vec<f64>,
        y: Vec<(TArrayD, TArrayD)>,
    ) -> Result<Self, Error> {
        let n = graph.len();
        let m = y.len();
        count(m)?;
        if x_low.len() != n
            || x_high.len() != n
            || y.iter()
                .any(|(a, b)| a.as_slice().len() != n || b.as_slice().len() != n)
        {
            return Err(invalid("inconsistent graph error array lengths"));
        }
        let (low, high) = y.into_iter().map(|(l, h)| (Some(l), Some(h))).unzip();
        Ok(Self {
            graph: Member::new(graph),
            sum_errors_mode: 0,
            x_low: Values::Owned(x_low),
            x_high: Values::Owned(x_high),
            y_low: Values::Owned(low),
            y_high: Values::Owned(high),
            fills: Values::Owned(vec![
                TAttFill {
                    color: 19,
                    style: 1001
                };
                m
            ]),
            lines: Values::Owned(vec![
                TAttLine {
                    color: 1,
                    style: 1,
                    width: 1
                };
                m
            ]),
        })
    }
    pub fn graph(&self) -> &TGraph {
        &self.graph
    }
    pub fn x_errors(&self) -> (&[f64], &[f64]) {
        (self.x_low.as_slice(), self.x_high.as_slice())
    }
    pub fn y_errors(&self) -> impl ExactSizeIterator<Item = (&[f64], &[f64])> {
        self.y_low
            .as_slice()
            .iter()
            .zip(self.y_high.as_slice())
            .map(|(a, b)| {
                (
                    a.as_ref().unwrap().as_slice(),
                    b.as_ref().unwrap().as_slice(),
                )
            })
    }
    pub fn fills(&self) -> &[TAttFill] {
        self.fills.as_slice()
    }
    pub fn lines(&self) -> &[TAttLine] {
        self.lines.as_slice()
    }
}

fn errors(
    w: &mut Wire<'_>,
    input: &mut Input,
    n: usize,
    m: usize,
) -> Result<Values<Option<TArrayD>>, Error> {
    let (version, mut b) = w.frame_any()?;
    if !matches!(version, 9 | 10) {
        return Err(b.unsupported("TArrayD vector version"));
    }
    if b.count()? != m || m > b.remaining() / 4 {
        return Err(b.bad("graph Y uncertainty count"));
    }
    let mut data = BudgetArray::empty_slots(&input.budget, m)?;
    for slot in data.as_mut_slice() {
        let row = TArrayD::read(&mut b, input)?;
        if row.as_slice().len() != n {
            return Err(b.bad("graph Y uncertainty length"));
        }
        *slot = Some(row);
    }
    b.finish()?;
    Ok(Values::Loaded(data))
}

macro_rules! styles {
    ($read:ident, $write:ident, $ty:ident, $($field:ident),+) => {
        fn $read(w: &mut Wire<'_>, input: &mut Input, m: usize) -> Result<Values<$ty>, Error> {
            let (version, mut b) = w.frame_any()?;
            let memberwise = match version {
                9 | 10 => false,
                0x4009 | 0x400a if matches!(b.u16()?, 1 | 2) => true,
                _ => return Err(b.unsupported("graph drawing attribute vector version")),
            };
            if b.count()? != m || m > b.remaining()/size_of::<$ty>() {
                return Err(b.bad("graph drawing attribute count"));
            }
            let mut data = BudgetArray::filled(&input.budget, m, $ty::default(), w.origin())?;
            if memberwise {
                $(for item in data.as_mut_slice() { item.$field = b.u16()? as i16; })+
            } else {
                for item in data.as_mut_slice() { *item = $ty::read(&mut b, input)?; }
            }
            b.finish()?;
            Ok(Values::Loaded(data))
        }
        fn $write<W: Write + Seek>(items: &[$ty], e: &mut Encoder<'_, W>) -> io::Result<()> {
            let at = e.begin_frame(0x400a)?;
            e.u16(2)?;
            e.u32(items.len() as u32)?;
            $(for item in items { item.$field.encode(e)?; })+
            e.end_frame(at)
        }
    }
}
styles!(read_fills, write_fills, TAttFill, color, style);
styles!(read_lines, write_lines, TAttLine, color, style, width);

impl Model for TGraphMultiErrors {
    const NAME: &'static [u8] = b"TGraphMultiErrors";
    const NEEDS_CATALOG: bool = true;
    fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let mut b = w.frame(1)?;
        let graph = Member::<TGraph>::read(&mut b, input)?;
        let n = graph.len();
        let m = b.count()?;
        let value = Self {
            graph,
            sum_errors_mode: b.u32()? as i32,
            x_low: read_array(&mut b, n, input)?,
            x_high: read_array(&mut b, n, input)?,
            y_low: errors(&mut b, input, n, m)?,
            y_high: errors(&mut b, input, n, m)?,
            fills: read_fills(&mut b, input, m)?,
            lines: read_lines(&mut b, input, m)?,
        };
        b.finish()?;
        Ok(value)
    }
    fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
        v(dictionary(Self::NAME))?;
        self.graph.visit(v)
    }
    fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let at = e.begin_frame(1)?;
        self.graph.write(e)?;
        let m = self.y_low.as_slice().len() as u32;
        e.u32(m)?;
        self.sum_errors_mode.encode(e)?;
        write_array(&self.x_low, e)?;
        write_array(&self.x_high, e)?;
        for column in [&self.y_low, &self.y_high] {
            let vector = e.begin_frame(10)?;
            e.u32(m)?;
            for row in column.as_slice().iter().flatten() {
                row.write(e)?;
            }
            e.end_frame(vector)?;
        }
        write_fills(self.fills(), e)?;
        write_lines(self.lines(), e)?;
        e.end_frame(at)
    }
}
