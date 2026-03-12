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
///     px: f32,
///     py: f64,
///     tracks_pt: Vec<f32>,
/// }
///
/// impl froot::FromEntry for Event {
///     fn projection() -> &'static [&'static str] {
///         &["px", "py", "tracks_pt"]
///     }
///
///     fn from_entry(entry: &froot::Entry) -> froot::Result<Self> {
///         Ok(Self {
///             px: entry.get("px")?,
///             py: entry.get("py")?,
///             tracks_pt: entry.get_slice::<f32>("tracks_pt")?.to_vec(),
///         })
///     }
/// }
///
/// let file = froot::File::open("data.root")?;
/// let tree = file.tree("Events")?;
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
    ///     i: i32,
    ///     arr: [i32; 2],
    /// }
    ///
    /// impl froot::FromEntry for Event {
    ///     fn projection() -> &'static [&'static str] {
    ///         &["i", "arr"]
    ///     }
    ///
    ///     fn from_entry(entry: &froot::Entry) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             i: entry.get("i")?,
    ///             arr: entry.get("arr")?,
    ///         })
    ///     }
    /// }
    ///
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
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
