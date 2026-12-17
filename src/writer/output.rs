use super::WriteStage;
use crate::{CancellationToken, Error, ErrorKind, cancellation};
use std::io::{self, Seek, SeekFrom, Write};

/// The writer owns the caller's destination. Cancellation stops subsequent
/// backend calls while a call already in progress can return normally.
pub(super) struct Output<W> {
    inner: W,
    cancellation: Option<CancellationToken>,
    wrote: bool,
}

impl<W> Output<W> {
    pub(super) fn new(inner: W, cancellation: Option<CancellationToken>) -> Self {
        Self {
            inner,
            cancellation,
            wrote: false,
        }
    }

    pub(super) fn into_inner(self) -> W {
        self.inner
    }

    pub(super) fn check(&self, context: &'static str, offset: u64) -> Result<(), Error> {
        cancellation::check(self.cancellation.as_ref(), context, offset)
    }

    pub(super) fn check_io(&self) -> io::Result<()> {
        cancellation::check_io(self.cancellation.as_ref())
    }

    pub(super) fn cancellation(&self) -> Option<&CancellationToken> {
        self.cancellation.as_ref()
    }

    pub(super) fn sync(
        &mut self,
        operation: fn(&mut W) -> io::Result<()>,
        context: &'static str,
        extent: u64,
    ) -> Result<(), Error> {
        self.check_io()
            .and_then(|()| operation(&mut self.inner))
            .map_err(|cause| {
                let unsupported = cause.kind() == io::ErrorKind::Unsupported;
                let mut error = Error::io(context, extent, 0, cause);
                if unsupported {
                    error.kind = ErrorKind::Unsupported;
                }
                error
            })
    }

    pub(super) fn bootstrap_stage(&self, error: &Error) -> WriteStage {
        if error.kind == ErrorKind::Cancelled && !self.wrote {
            WriteStage::Untouched
        } else {
            WriteStage::Incomplete
        }
    }
}

impl<W: Write> Write for Output<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        cancellation::check_io(self.cancellation.as_ref())?;
        let count = self.inner.write(bytes)?;
        self.wrote |= count != 0;
        Ok(count)
    }

    fn write_all(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        if self.cancellation.is_none() {
            return self.inner.write_all(bytes);
        }
        while !bytes.is_empty() {
            match self.write(bytes) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => bytes = &bytes[count..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        cancellation::check_io(self.cancellation.as_ref())?;
        self.inner.flush()
    }
}

impl<W: Seek> Seek for Output<W> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        cancellation::check_io(self.cancellation.as_ref())?;
        self.inner.seek(to)
    }

    fn stream_position(&mut self) -> io::Result<u64> {
        cancellation::check_io(self.cancellation.as_ref())?;
        self.inner.stream_position()
    }
}
