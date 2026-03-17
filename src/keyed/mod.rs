mod read;

use crate::directory::DirectoryWriter;
use crate::object::ToRootObject;
use crate::writer::PendingWritableObject;
use crate::{Error, ErrorContext, Result, UnsupportedKind};

pub(crate) use read::decode_keyed_object;

pub(crate) trait KeyedWriteType: Sized {
    type FileWriter<'a>;

    type DirectoryWriter<'a, 'b>
    where
        'b: 'a;

    fn to_pending_keyed_object(&self) -> Result<PendingWritableObject> {
        Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "this keyed ROOT type is written through a streaming builder, not as a payload-backed object",
            },
            context: Box::new(ErrorContext::default()),
        })
    }

    fn create_keyed_file_writer<'a>(
        _file: &'a mut crate::File,
        _path: &str,
    ) -> Result<Self::FileWriter<'a>> {
        Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "payload-backed keyed objects do not support streaming writers",
            },
            context: Box::new(ErrorContext::default()),
        })
    }

    fn create_keyed_directory_writer<'a, 'b>(
        _directory: &'a mut DirectoryWriter<'b>,
        _path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>> {
        Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "payload-backed keyed objects do not support streaming writers",
            },
            context: Box::new(ErrorContext::default()),
        })
    }
}

impl<T> KeyedWriteType for T
where
    T: ToRootObject,
{
    type FileWriter<'a> = ();

    type DirectoryWriter<'a, 'b>
        = ()
    where
        'b: 'a;

    fn to_pending_keyed_object(&self) -> Result<PendingWritableObject> {
        PendingWritableObject::from_public(&self.to_root_object()?)
    }
}
