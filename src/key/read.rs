use std::rc::Rc;

use crate::Result;
use crate::keyed::decode_keyed_object;
use crate::object::FromRootObject;

use super::Key;

impl Key {
    /// Reads and converts the object referenced by this key.
    ///
    /// The requested type `T` is produced through [`crate::FromRootObject`].
    /// Built-in ROOT wrappers such as [`crate::Tree`], [`crate::Directory`],
    /// [`crate::Object`], and the collection wrapper types implement that
    /// conversion directly. Any type that implements
    /// [`crate::FromDynamicObject`] can also be read directly from a dynamic
    /// top-level object.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let object = file.key("name")?.read::<froot::Object>()?;
    /// # let _ = object;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn read<T>(&self) -> Result<T>
    where
        T: FromRootObject,
    {
        let context = self.object_context();
        let object = decode_keyed_object(
            Rc::clone(&self.state),
            self.file_version,
            &self.raw,
            &self.path,
            context.clone(),
        )
        .map_err(|error| error.with_context(context))?;
        T::from_root_object(object)
    }
}
