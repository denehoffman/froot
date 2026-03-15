use crate::Result;
use crate::dynamic::{DynamicObject, FromDynamicObject};

/// Logical wrapper for ROOT `TVector3`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vector3Object {
    x: f64,
    y: f64,
    z: f64,
}

impl Vector3Object {
    #[must_use]
    pub fn x(&self) -> f64 {
        self.x
    }

    #[must_use]
    pub fn y(&self) -> f64 {
        self.y
    }

    #[must_use]
    pub fn z(&self) -> f64 {
        self.z
    }
}

impl FromDynamicObject for Vector3Object {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self> {
        Ok(Self {
            x: object.get("fX")?,
            y: object.get("fY")?,
            z: object.get("fZ")?,
        })
    }
}

/// Logical wrapper for ROOT `TLorentzVector`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LorentzVectorObject {
    p: Vector3Object,
    e: f64,
}

impl LorentzVectorObject {
    #[must_use]
    pub fn p(&self) -> Vector3Object {
        self.p
    }

    #[must_use]
    pub fn x(&self) -> f64 {
        self.p.x()
    }

    #[must_use]
    pub fn y(&self) -> f64 {
        self.p.y()
    }

    #[must_use]
    pub fn z(&self) -> f64 {
        self.p.z()
    }

    #[must_use]
    pub fn e(&self) -> f64 {
        self.e
    }
}

impl FromDynamicObject for LorentzVectorObject {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self> {
        Ok(Self {
            p: object.get_object("fP")?.cast::<Vector3Object>()?,
            e: object.get("fE")?,
        })
    }
}
