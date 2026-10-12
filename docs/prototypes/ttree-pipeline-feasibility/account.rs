//! THROWAWAY tracked-capacity experiment, not allocator/RSS instrumentation.
use std::{cell::Cell, mem::size_of, rc::Rc};
pub type Result<T> = std::result::Result<T, String>;
struct State {
    limit: Cell<usize>,
    live: Cell<usize>,
    peak: Cell<usize>,
}
#[derive(Clone)]
pub struct Budget(Rc<State>);
impl Budget {
    pub fn new(limit: usize) -> Self {
        let baseline = size_of::<State>() + 2 * size_of::<usize>();
        assert!(limit >= baseline);
        Self(Rc::new(State {
            limit: Cell::new(limit),
            live: Cell::new(baseline),
            peak: Cell::new(baseline),
        }))
    }
    pub fn reserve(&self, bytes: usize, label: &'static str) -> Result<Charge> {
        let next = self
            .live()
            .checked_add(bytes)
            .ok_or("accounting overflow")?;
        if next > self.limit() {
            return Err(format!(
                "pressure({label}): live={} request={bytes} limit={}",
                self.live(),
                self.limit()
            ));
        }
        self.0.live.set(next);
        self.0.peak.set(self.peak().max(next));
        Ok(Charge {
            budget: self.clone(),
            bytes,
        })
    }
    pub fn live(&self) -> usize {
        self.0.live.get()
    }
    pub fn peak(&self) -> usize {
        self.0.peak.get()
    }
    pub fn limit(&self) -> usize {
        self.0.limit.get()
    }
    pub fn set_limit(&self, limit: usize) -> Result<()> {
        if limit < self.live() {
            return Err("cannot revoke live reservations".into());
        }
        self.0.limit.set(limit);
        Ok(())
    }
    pub fn show(&self, label: &str) {
        println!(
            "{label}: accounted live={} peak={} limit={}",
            self.live(),
            self.peak(),
            self.limit()
        );
    }
}
pub struct Charge {
    budget: Budget,
    bytes: usize,
}
impl Drop for Charge {
    fn drop(&mut self) {
        self.budget.0.live.set(self.budget.live() - self.bytes);
    }
}
pub struct Tracked<T> {
    pub data: Vec<T>,
    charge: Charge,
}
impl<T> Tracked<T> {
    pub fn new(budget: &Budget, capacity: usize, label: &'static str) -> Result<Self> {
        let bytes = capacity
            .checked_mul(size_of::<T>())
            .ok_or("capacity overflow")?;
        Self::from_charge(budget.reserve(bytes, label)?, capacity)
    }
    pub fn from_charge(charge: Charge, capacity: usize) -> Result<Self> {
        if capacity.checked_mul(size_of::<T>()) != Some(charge.bytes) {
            return Err("reservation/type mismatch".into());
        }
        let mut data = Vec::new();
        data.try_reserve_exact(capacity)
            .map_err(|e| e.to_string())?;
        // This probe uses the standard allocator and refuses a different visible capacity.
        if data.capacity() != capacity {
            return Err("allocator capacity differs from exact reservation".into());
        }
        Ok(Self { data, charge })
    }
    pub fn capacity(&self) -> usize {
        self.data.capacity()
    }
    pub fn push(&mut self, value: T) -> Result<()> {
        if self.data.len() == self.capacity() {
            return Err("implicit Vec growth forbidden".into());
        }
        self.data.push(value);
        Ok(())
    }
    pub fn resize(&mut self, len: usize, value: T) -> Result<()>
    where
        T: Clone,
    {
        if len > self.capacity() {
            return Err("implicit Vec growth forbidden".into());
        }
        self.data.resize(len, value);
        Ok(())
    }
    pub fn growth_charge(&self, desired: usize, label: &'static str) -> Result<Option<Charge>> {
        if desired <= self.capacity() {
            return Ok(None);
        }
        let capacity = desired.next_power_of_two();
        let bytes = capacity
            .checked_mul(size_of::<T>())
            .ok_or("growth overflow")?;
        self.charge.budget.reserve(bytes, label).map(Some)
    }
    pub fn grow(&mut self, charge: Option<Charge>) -> Result<()>
    where
        T: Clone,
    {
        if let Some(charge) = charge {
            let capacity = charge.bytes / size_of::<T>();
            let mut replacement = Self::from_charge(charge, capacity)?;
            replacement.data.extend_from_slice(&self.data);
            let old = std::mem::replace(self, replacement);
            drop(old); // Old+new storage remained charged until copying completed.
        }
        Ok(())
    }
}
