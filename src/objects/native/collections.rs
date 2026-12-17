//! Object pointers are key-relative on disk. In memory a repeated pointer
//! names an earlier slot, so changing the output key cannot break the link.
use super::*;
use crate::objects::declaration::{USER_MAP, USER_STRING};
use crate::wire::Pointer;
use std::cell::Cell;

mod clones;
pub use clones::TClonesArray;

// The same type list drives dispatch, construction and serialization.
macro_rules! members {
    ($($ty:ident),+ $(,)?) => {
        /// An object stored through a ROOT collection pointer.
        #[non_exhaustive]
        pub enum CollectionValue {
            TObjString { object: TObject, value: TString },
            TNamed { object: TObject, name: TString, title: TString },
            $($ty($ty)),+
        }

        $(impl From<$ty> for CollectionValue {
            fn from(value: $ty) -> Self { Self::$ty(value) }
        })+

        impl CollectionValue {
            pub fn class_name(&self) -> &'static [u8] {
                match self {
                    Self::TObjString { .. } => b"TObjString",
                    Self::TNamed { .. } => b"TNamed",
                    $(Self::$ty(_) => $ty::NAME),+
                }
            }

            pub(super) fn read(class: &[u8], w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
                Ok(match class {
                    b"TObjString" | b"TNamed" => {
                        let mut b = w.frame(1)?;
                        let object = TObject::read(&mut b, input)?;
                        let value = TString::read(&mut b, input)?;
                        let result = if class == b"TObjString" {
                            Self::TObjString { object, value }
                        } else {
                            Self::TNamed { object, name: value, title: TString::read(&mut b, input)? }
                        };
                        b.finish()?;
                        result
                    }
                    $(name if name == $ty::NAME => Self::$ty($ty::read(w, input)?),)+
                    _ => return Err(w.unsupported("unsupported ROOT collection member")),
                })
            }

            pub(super) fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
                match self {
                    Self::TObjString { object, value } => {
                        let start = e.begin_frame(1)?;
                        object.write(e)?;
                        value.write(e)?;
                        e.end_frame(start)
                    }
                    Self::TNamed { object, name, title } =>
                        e.named_with_status(name.as_bytes(), title.as_bytes(), object.unique_id, object.status_bits),
                    $(Self::$ty(value) => value.write(e)),+
                }
            }

            fn validate(&self) -> Result<(), Error> {
                match self {
                    Self::TObjString { object, value } => {
                        object.validate()?;
                        value.validate()
                    }
                    Self::TNamed { object, name, title } => {
                        object.validate()?;
                        name.validate()?;
                        title.validate()
                    }
                    $(Self::$ty(value) => value.validate()),+
                }
            }

            pub(super) fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
                match self {
                    Self::TObjString { .. } => v(&USER_STRING),
                    Self::TNamed { .. } => Ok(()),
                    $(Self::$ty(value) => value.visit(v)),+
                }
            }
        }
    };
}

members!(
    TObject,
    TBits,
    TVector2,
    TVector3,
    TLorentzVector,
    TVectorF,
    TVectorD,
    TMatrixF,
    TMatrixD,
    TMatrixFSym,
    TMatrixDSym,
    TBox,
    TExec,
    TColor,
    TRefArray,
    TRef,
    TProcessID,
    TProcessUUID,
    THashTable,
    TText,
    TLatex,
    TFeldmanCousins,
    TFriendElement,
    TChainElement,
    TList,
    THashList,
    TObjArray,
    TClonesArray,
    TMap,
    TGraph,
    TGraphErrors,
    TGraphAsymmErrors,
    TH2Poly,
    TH2PolyBin,
    RooFitResult,
    RooArgList,
    RooRealVar,
    RooUniformBinning,
    TF1,
    TFormula,
    TF1Convolution,
    TF1NormSum,
    TLimitDataSource,
    TPad,
    TPave,
    TPaveText,
    TPaveStats,
    TRefTable,
    TGraphMultiErrors,
    TMultiGraph,
    TScatter,
    TConfidenceLevel,
    TEfficiency,
    TH1C,
    TH1S,
    TH1I,
    TH1L,
    TH1F,
    TH1D,
    TH2C,
    TH2S,
    TH2I,
    TH2L,
    TH2F,
    TH2D,
    TH3C,
    TH3S,
    TH3I,
    TH3L,
    TH3F,
    TH3D,
);

impl CollectionValue {
    pub fn string(bytes: impl AsRef<[u8]>) -> Self {
        Self::TObjString {
            object: TObject::default(),
            value: TString::new(bytes),
        }
    }

    pub fn string_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::TObjString { value, .. } => Some(value.as_bytes()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    List,
    Array,
    Table,
    Map,
}
impl Kind {
    fn version(self) -> u16 {
        match self {
            Self::List => 5,
            Self::Map | Self::Array | Self::Table => 3,
        }
    }
    fn width(self) -> usize {
        match self {
            Self::Map => 2,
            _ => 1,
        }
    }
}

use std::rc::Rc;

// An array may contain references to members of a sibling array, as in
// TCanvas's palette. Install positions before descent, then publish only
// complete objects. Ancestor references cannot form Rc cycles.
#[derive(Default)]
pub(in crate::objects) struct References {
    slots: Option<BudgetArray<Option<Definition>>>,
    used: usize,
    scope: Option<Rc<Scope>>,
}

struct Definition {
    position: usize,
    value: Option<Rc<Shared>>,
}

impl References {
    fn begin(&mut self, position: usize, budget: &MemoryBudget) -> Result<usize, Error> {
        if self.slots.is_none() || self.slots.as_ref().unwrap().as_slice().len() == self.used {
            let mut slots = BudgetArray::empty_slots(budget, self.used.saturating_mul(2).max(8))?;
            if let Some(previous) = &mut self.slots {
                slots.as_mut_slice()[..self.used].swap_with_slice(previous.as_mut_slice());
            }
            self.slots = Some(slots);
        }
        let at = self.used;
        self.slots.as_mut().unwrap().as_mut_slice()[at] = Some(Definition {
            position,
            value: None,
        });
        self.used += 1;
        Ok(at)
    }
    fn finish(&mut self, i: usize, value: Rc<Shared>) {
        self.slots.as_mut().unwrap().as_mut_slice()[i]
            .as_mut()
            .unwrap()
            .value = Some(value);
    }
    fn lookup(&self, position: usize) -> Option<Rc<Shared>> {
        let entries = &self.slots.as_ref()?.as_slice()[..self.used];
        let index = entries
            .binary_search_by_key(&position, |slot| slot.as_ref().unwrap().position)
            .ok()?;
        entries[index].as_ref()?.value.clone()
    }
    fn scope(&mut self, budget: &MemoryBudget) -> Result<Rc<Scope>, Error> {
        if self.scope.is_none() {
            self.scope = Some(Rc::new(Scope {
                _charge: budget.reserve((size_of::<Scope>() + 2 * size_of::<usize>()) as u64)?,
                generation: Cell::new(0),
                active: Cell::new(false),
            }));
        }
        Ok(self.scope.as_ref().unwrap().clone())
    }
}

// Each walk (validation, dictionary collection, measurement, output) gets
// fresh tags. A nested list written by itself can define its aliases anew.
struct Scope {
    _charge: crate::Reservation,
    generation: Cell<u64>,
    active: Cell<bool>,
}
struct Pass<'a> {
    scope: &'a Scope,
    outer: bool,
}
impl Scope {
    fn enter(&self) -> Pass<'_> {
        let outer = !self.active.replace(true);
        if outer {
            self.generation.set(self.generation.get() + 1);
        }
        Pass { scope: self, outer }
    }
}
impl Drop for Pass<'_> {
    fn drop(&mut self) {
        if self.outer {
            self.scope.active.set(false);
        }
    }
}

struct Shared {
    value: CollectionValue,
    _charge: Option<crate::Reservation>,
    generation: Cell<u64>,
    tag: Cell<u32>,
    height: usize,
}
impl Shared {
    fn new(value: CollectionValue, charge: Option<crate::Reservation>, height: usize) -> Rc<Self> {
        Rc::new(Self {
            value,
            _charge: charge,
            generation: Cell::new(0),
            tag: Cell::new(0),
            height,
        })
    }
    fn first(&self, pass: &Option<Pass<'_>>) -> bool {
        let Some(pass) = pass else { return true };
        let generation = pass.scope.generation.get();
        self.generation.replace(generation) != generation
    }
}

struct Link {
    target: Option<Rc<Shared>>,
    option: Option<TString>,
}

impl Link {
    fn new(value: Option<CollectionValue>, option: Option<TString>) -> Option<Self> {
        Some(Self {
            target: value.map(|v| Shared::new(v, None, 1)),
            option,
        })
    }
}

struct Collection {
    scope: Option<Rc<Scope>>,
    object: TObject,
    name: TString,
    lower_bound: i32,
    links: Values<Option<Link>>,
}

impl Collection {
    fn new(name: impl AsRef<[u8]>, lower_bound: i32, links: Vec<Option<Link>>) -> Self {
        Self {
            scope: None,
            object: TObject::default(),
            name: TString::new(name),
            lower_bound,
            links: Values::Owned(links),
        }
    }

    fn link(&self, i: usize) -> &Link {
        self.links.as_slice()[i]
            .as_ref()
            .expect("initialized collection slot")
    }

    fn value(&self, i: usize) -> Option<&CollectionValue> {
        self.link(i).target.as_ref().map(|v| &v.value)
    }

    fn read(kind: Kind, w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
        let (version, mut b) = w.frame_any()?;
        let (object, name) = match (kind, version) {
            (Kind::List, 4 | 5) | (Kind::Array | Kind::Map | Kind::Table, 3) => {
                (TObject::read(&mut b, input)?, TString::read(&mut b, input)?)
            }
            (Kind::Array | Kind::Map, 2) => (TObject::default(), TString::read(&mut b, input)?),
            (Kind::Array | Kind::Map, 1) => (TObject::default(), TString::new([])),
            _ => return Err(b.unsupported("ROOT collection version")),
        };
        let len = b
            .count()?
            .checked_mul(kind.width())
            .ok_or_else(|| b.bad("collection size overflow"))?;
        let lower_bound = if kind == Kind::Array {
            b.u32()? as i32
        } else {
            0
        };
        if len > b.remaining() / 4 {
            return Err(b.bad("truncated collection"));
        }
        let mut links = BudgetArray::<Option<Link>>::empty_slots(&input.budget, len)?;
        for i in 0..len {
            let position = b.at;
            let target = match input.pointers.pointer(&mut b, &input.budget)? {
                Pointer::Null => None,
                Pointer::Object { class, mut body } => {
                    let index = input.pointers.members.begin(position, &input.budget)?;
                    let charge = input
                        .budget
                        .reserve((size_of::<Shared>() + 2 * size_of::<usize>()) as u64)?;
                    let (value, height) = input.nested(&mut body, |w, i| {
                        let value = CollectionValue::read(class, w, i)?;
                        Ok((value, 1 + i.pointers.height))
                    })?;
                    body.finish()?;
                    let target = Shared::new(value, Some(charge), height);
                    input.pointers.members.finish(index, target.clone());
                    Some(target)
                }
                Pointer::Reference(at) => {
                    let target =
                        input.pointers.members.lookup(at).ok_or_else(|| {
                            b.unsupported("cyclic or external collection reference")
                        })?;
                    // A long chain of sibling aliases can be deeper than
                    // the syntax on disk. Bound the resulting graph too.
                    if input.pointers.depth + target.height > MAX_DEPTH {
                        return Err(b.unsupported("ROOT reference nesting limit"));
                    }
                    input.pointers.height = input.pointers.height.max(target.height);
                    Some(target)
                }
            };
            let option = if kind == Kind::List {
                Some(TString::read(&mut b, input)?)
            } else {
                None
            };
            links.as_mut_slice()[i] = Some(Link { target, option });
        }
        b.finish()?;
        let scope = if len == 0 {
            None
        } else {
            Some(input.pointers.members.scope(&input.budget)?)
        };
        Ok(Self {
            scope,
            object,
            name,
            lower_bound,
            links: Values::Loaded(links),
        })
    }

    fn write<W: Write + Seek>(&self, kind: Kind, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let start = e.begin_frame(kind.version())?;
        self.object.write(e)?;
        self.name.write(e)?;
        e.u32((self.links.as_slice().len() / kind.width()) as u32)?;
        if kind == Kind::Array {
            e.u32(self.lower_bound as u32)?;
        }
        let pass = self.scope.as_deref().map(Scope::enter);
        for link in self.links.as_slice().iter().flatten() {
            match &link.target {
                None => e.u32(0)?,
                Some(target) if !target.first(&pass) => e.u32(target.tag.get())?,
                Some(target) => {
                    let (at, tag) = e.object(target.value.class_name())?;
                    target.tag.set(tag);
                    target.value.write(e)?;
                    e.end_frame(at)?;
                }
            }
            if let Some(option) = &link.option {
                option.write(e)?;
            }
        }
        e.end_frame(start)
    }
}

macro_rules! collection {
    ($(#[$meta:meta])* $ty:ident, $kind:ident) => {
        $(#[$meta])*
        pub struct $ty(Collection);

        impl $ty {
            pub fn name(&self) -> &[u8] { self.0.name.as_bytes() }
            pub fn len(&self) -> usize { self.0.links.as_slice().len() / Kind::$kind.width() }
            pub fn is_empty(&self) -> bool { self.len() == 0 }
        }

        impl Model for $ty {
            const NEEDS_CATALOG: bool = true;
            const NAME: &'static [u8] = stringify!($ty).as_bytes();
            fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
                Collection::read(Kind::$kind, w, input).map(Self)
            }
            fn validate(&self) -> Result<(), Error> {
                count(self.len())?;
                self.0.object.validate()?;
                self.0.name.validate()?;
                let pass=self.0.scope.as_deref().map(Scope::enter);
                for link in self.0.links.as_slice().iter().flatten() {
                    if let Some(option) = &link.option { option.validate()?; }
                    if let Some(value) = &link.target && value.first(&pass) { value.value.validate()?; }
                }
                Ok(())
            }
            fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
                if Kind::$kind == Kind::Map { v(&USER_MAP)?; }
                let pass=self.0.scope.as_deref().map(Scope::enter);
                for link in self.0.links.as_slice().iter().flatten() {
                    if let Some(value) = &link.target && value.first(&pass) { value.value.visit(v)?; }
                }
                Ok(())
            }
            fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
                self.0.write(Kind::$kind, e)
            }
        }
    };
}

macro_rules! list {
    ($ty:ident) => {
        collection!(
            /// An ordered sequence of object pointers and per-link options.
            $ty,
            List
        );
        impl $ty {
            pub fn new(
                name: impl AsRef<[u8]>,
                values: impl IntoIterator<Item = CollectionValue>,
            ) -> Self {
                Self::with_options(name, values.into_iter().map(|v| (v, TString::new([]))))
            }
            pub fn with_options(
                name: impl AsRef<[u8]>,
                values: impl IntoIterator<Item = (CollectionValue, TString)>,
            ) -> Self {
                Self(Collection::new(
                    name,
                    0,
                    values
                        .into_iter()
                        .map(|(v, o)| Link::new(Some(v), Some(o)))
                        .collect(),
                ))
            }
            pub fn entries(
                &self,
            ) -> impl ExactSizeIterator<Item = (Option<&CollectionValue>, &[u8])> {
                (0..self.len()).map(|i| {
                    (
                        self.0.value(i),
                        self.0.link(i).option.as_ref().unwrap().as_bytes(),
                    )
                })
            }
        }
    };
}
list!(TList);
list!(THashList);

collection!(
    /// ROOT hash-table elements in their serialized order.
    THashTable,
    Table
);
impl THashTable {
    pub fn new(name: impl AsRef<[u8]>, values: impl IntoIterator<Item = CollectionValue>) -> Self {
        Self(Collection::new(
            name,
            0,
            values
                .into_iter()
                .map(|v| Link::new(Some(v), None))
                .collect(),
        ))
    }
    pub fn entries(&self) -> impl ExactSizeIterator<Item = Option<&CollectionValue>> {
        (0..self.len()).map(|i| self.0.value(i))
    }
}

collection!(
    /// An indexed array of nullable pointers.
    TObjArray,
    Array
);
impl TObjArray {
    pub fn new(
        name: impl AsRef<[u8]>,
        lower_bound: i32,
        values: impl IntoIterator<Item = Option<CollectionValue>>,
    ) -> Self {
        Self(Collection::new(
            name,
            lower_bound,
            values.into_iter().map(|v| Link::new(v, None)).collect(),
        ))
    }
    pub fn lower_bound(&self) -> i32 {
        self.0.lower_bound
    }
    /// Look up a ROOT index, including a nonzero lower bound.
    pub fn get(&self, index: i32) -> Option<&CollectionValue> {
        let i = usize::try_from(i64::from(index) - i64::from(self.lower_bound())).ok()?;
        if i >= self.len() {
            return None;
        }
        self.0.value(i)
    }
}

collection!(
    /// ROOT key/value pointers in serialization order.
    TMap,
    Map
);
impl TMap {
    pub fn new(
        name: impl AsRef<[u8]>,
        pairs: impl IntoIterator<Item = (CollectionValue, CollectionValue)>,
    ) -> Self {
        Self(Collection::new(
            name,
            0,
            pairs
                .into_iter()
                .flat_map(|(k, v)| [Link::new(Some(k), None), Link::new(Some(v), None)])
                .collect(),
        ))
    }
    pub fn pairs(
        &self,
    ) -> impl ExactSizeIterator<Item = (Option<&CollectionValue>, Option<&CollectionValue>)> {
        (0..self.len()).map(|i| (self.0.value(2 * i), self.0.value(2 * i + 1)))
    }
}

impl Default for TList {
    fn default() -> Self {
        let mut result = Self::new([], []);
        result.0.object.status_bits = 0x4000;
        result
    }
}

impl TList {
    // Compound layouts can store aliases across several inline lists.
    pub(super) fn together<R>(&self, visit: impl FnOnce() -> R) -> R {
        let _pass = self.0.scope.as_deref().map(Scope::enter);
        visit()
    }
    pub(in crate::objects) fn read_plot(
        w: &mut Wire<'_>,
        budget: &MemoryBudget,
        pointers: &mut crate::objects::plots::Pointers,
    ) -> Result<Self, Error> {
        Self::read(
            w,
            &mut Input {
                budget: budget.clone(),
                pointers,
            },
        )
    }
}

/// A plot owned by a collection. Dereferences to its ordinary typed API.
pub struct Member<T> {
    value: Box<T>,
    _charge: Option<crate::Reservation>,
}

impl<T> std::ops::Deref for Member<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> Member<T> {
    pub(super) fn new(value: T) -> Self {
        Self {
            value: Box::new(value),
            _charge: None,
        }
    }
}

macro_rules! plot {
    ($class:ident, $parse:expr) => {
        type $class = Member<crate::$class>;
        impl From<crate::$class> for CollectionValue {
            fn from(value: crate::$class) -> Self {
                Self::$class(Member::new(value))
            }
        }
        impl Model for $class {
            const NAME: &'static [u8] = <crate::$class as codec::Codec>::CLASS;
            fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
                let charge = input.budget.reserve_at(
                    size_of::<crate::$class>() as u64,
                    "embedded plot",
                    w.origin(),
                )?;
                let value = $parse(w, &input.budget, input.pointers)?;
                Ok(Self {
                    value: Box::new(value),
                    _charge: Some(charge),
                })
            }
            fn validate(&self) -> Result<(), Error> {
                self.value.view().validate()
            }
            fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> {
                self.value.view().visit_declarations(v)
            }
            fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
                self.value.view().emit(e)
            }
        }
    };
}
plot!(TGraph, crate::TGraph::embedded);
plot!(TGraphErrors, crate::TGraphErrors::embedded);
plot!(TGraphAsymmErrors, crate::TGraphAsymmErrors::embedded);

macro_rules! histograms {
    ($($class:ident),+) => { $(plot!($class, crate::$class::embedded);)+ };
}
histograms!(
    TH1C, TH1S, TH1I, TH1L, TH1F, TH1D, TH2C, TH2S, TH2I, TH2L, TH2F, TH2D, TH3C, TH3S, TH3I, TH3L,
    TH3F, TH3D
);

macro_rules! composite {
    ($($class:ident),+) => { $(
        type $class = Member<crate::$class>;
        impl From<crate::$class> for CollectionValue {
            fn from(value: crate::$class) -> Self {
                Self::$class(Member::new(value))
            }
        }
        impl Model for $class {
            const NAME: &'static [u8] = crate::$class::NAME;
            const NEEDS_CATALOG: bool = <crate::$class as Model>::NEEDS_CATALOG;
            fn read(w: &mut Wire<'_>, input: &mut Input) -> Result<Self, Error> {
                let charge = input.budget.reserve_at(size_of::<crate::$class>() as u64, "embedded object", w.origin())?;
                let value = crate::$class::read(w, input)?;
                Ok(Self {value: Box::new(value), _charge: Some(charge)})
            }
            fn validate(&self) -> Result<(), Error> { self.value.validate() }
            fn visit(&self, v: &mut Visit<'_>) -> Result<(), Error> { self.value.visit(v) }
            fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> { self.value.write(e) }
        }
    )+ };
}
composite!(
    TH2Poly,
    TH2PolyBin,
    RooFitResult,
    RooArgList,
    RooRealVar,
    RooUniformBinning,
    TF1,
    TFormula,
    TF1Convolution,
    TF1NormSum,
    TLimitDataSource,
    TPad,
    TPave,
    TPaveText,
    TPaveStats,
    TRefTable,
    TGraphMultiErrors,
    TMultiGraph,
    TScatter,
    TConfidenceLevel,
    TEfficiency
);
