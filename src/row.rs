use std::marker::PhantomData;

use crate::selection::Selection;
use crate::tree::Tree;
use crate::{Entry, Result};

/// Trait for decoding an owned row type from a projected [`Entry`].
///
/// This trait is the typed-row layer over [`crate::Tree::select`]. Implementors
/// declare the branch projection they need up front and then decode each owned
/// row from the projected [`Entry`].
///
/// ```no_run
/// struct Event {
///     event: i32,
///     final_state: Particle,
/// }
///
/// struct Particle {
///     pt: f64,
/// }
///
/// impl froot::FromDynamicObject for Particle {
///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
///         Ok(Self {
///             pt: object.get("pt")?,
///         })
///     }
/// }
///
/// impl froot::FromEntry for Event {
///     fn projection() -> &'static [&'static str] {
///         &["event", "FinalState"]
///     }
///
///     fn from_entry(entry: &froot::Entry) -> froot::Result<Self> {
///         Ok(Self {
///             event: entry.get("event")?,
///             final_state: entry.cast_object("FinalState")?,
///         })
///     }
/// }
///
/// let file = froot::File::open("data.root")?;
/// let tree = file.read::<froot::Tree>("Events")?;
/// let rows = tree.rows::<Event>()?;
/// # let _ = rows;
/// # Ok::<(), froot::Error>(())
/// ```
pub trait FromEntry: Sized {
    /// Returns the branch projection required to build this row type.
    fn projection() -> &'static [&'static str];

    /// Decodes one owned row value from a projected entry.
    fn from_entry(entry: &Entry) -> Result<Self>;
}

/// Typed row iterator layered on top of [`Selection`].
///
/// Values are decoded lazily as iteration advances, using the projection
/// declared by [`FromEntry::projection`].
#[derive(Debug)]
pub struct Rows<T> {
    selection: Selection,
    marker: PhantomData<T>,
}

impl<T> Rows<T>
where
    T: FromEntry,
{
    pub(crate) fn new(tree: &Tree) -> Result<Self> {
        Ok(Self {
            selection: tree.select(T::projection())?,
            marker: PhantomData,
        })
    }
}

impl<T> Iterator for Rows<T>
where
    T: FromEntry,
{
    type Item = Result<T>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.selection.next()? {
            Ok(entry) => Some(T::from_entry(&entry)),
            Err(error) => Some(Err(error)),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.selection.size_hint()
    }

    fn nth(&mut self, n: usize) -> Option<Self::Item> {
        match self.selection.nth(n)? {
            Ok(entry) => Some(T::from_entry(&entry)),
            Err(error) => Some(Err(error)),
        }
    }
}

impl Tree {
    /// Returns a typed row iterator layered on top of [`Tree::select`].
    ///
    /// The row type declares its required projection through [`FromEntry`], and
    /// each yielded row is decoded lazily from the projected [`Entry`].
    ///
    /// ```no_run
    /// struct Event {
    ///     event: i32,
    ///     hits: Vec<Hit>,
    /// }
    ///
    /// struct Hit {
    ///     count: i32,
    /// }
    ///
    /// impl froot::FromDynamicObject for Hit {
    ///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             count: object.get("count")?,
    ///         })
    ///     }
    /// }
    ///
    /// impl froot::FromEntry for Event {
    ///     fn projection() -> &'static [&'static str] {
    ///         &["event", "clones"]
    ///     }
    ///
    ///     fn from_entry(entry: &froot::Entry) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             event: entry.get("event")?,
    ///             hits: entry.cast_clones("clones")?,
    ///         })
    ///     }
    /// }
    ///
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let rows = tree.rows::<Event>()?;
    /// # let _ = rows;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn rows<T>(&self) -> Result<Rows<T>>
    where
        T: FromEntry,
    {
        Rows::new(self)
    }
}
