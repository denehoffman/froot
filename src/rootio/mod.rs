pub(crate) mod classes;
pub(crate) mod payload;
pub(crate) mod read;
pub(crate) mod refs;
pub(crate) mod streamer;
pub(crate) mod write;

use crate::{Error, ErrorContext, Result, UnsupportedKind};

pub(crate) trait RootObjectCodec: Sized {
    const CLASS_NAME: &'static str;
    const VERSION: i16;

    fn encode_into(&self, buffer: &mut write::WriteBuffer, context: &mut write::WriteContext);

    #[allow(dead_code)]
    fn decode_from(
        _buffer: &mut read::ReadBuffer<'_>,
        _context: &mut read::ReadContext,
    ) -> Result<Self> {
        Err(Error::Unsupported {
            kind: UnsupportedKind::RootClassVersion {
                class_name: Self::CLASS_NAME.to_owned(),
                version: Self::VERSION,
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(Self::CLASS_NAME)
                    .with_class_version(Self::VERSION),
            ),
        })
    }

    #[allow(dead_code)]
    fn streamer() -> Option<streamer::StreamerDesc> {
        None
    }
}

pub(crate) fn encode_framed_object<T>(object: &T) -> Vec<u8>
where
    T: RootObjectCodec,
{
    let mut context = write::WriteContext;
    let mut body = write::WriteBuffer::new();
    object.encode_into(&mut body, &mut context);
    write::frame_bytes(T::VERSION, &body.into_bytes())
}
