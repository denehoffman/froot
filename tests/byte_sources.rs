use froot::io::{ByteSource, FileSource, MemorySource};

#[test]
fn memory_reads_are_exact_and_ranges_are_checked() {
    let source = MemorySource::new(b"abcdef".as_slice());
    let mut bytes = [0; 3];
    source.read_exact_at(2, &mut bytes).unwrap();
    assert_eq!(&bytes, b"cde");
    assert_eq!(source.len(), 6);
    source.read_exact_at(6, &mut []).unwrap();
    assert_eq!(
        source.read_exact_at(7, &mut []).unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );
    assert_eq!(
        source.read_exact_at(5, &mut bytes).unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );
    assert_eq!(
        source
            .read_exact_at(u64::MAX, &mut bytes)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidInput
    );
}

#[test]
fn cursor_source_handles_short_interrupted_and_failed_reads() {
    use froot::io::CursorSource;
    use std::io::{self, Cursor, Read, Seek, SeekFrom};
    struct ShortReader {
        inner: Cursor<Vec<u8>>,
        interrupted: bool,
        interrupted_seek: bool,
    }
    impl Read for ShortReader {
        fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
            if self.inner.position() == 2 && !self.interrupted {
                self.interrupted = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            let count = dst.len().min(1);
            self.inner.read(&mut dst[..count])
        }
    }
    impl Seek for ShortReader {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            if !self.interrupted_seek {
                self.interrupted_seek = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            self.inner.seek(pos)
        }
    }
    let source = CursorSource::new(ShortReader {
        inner: Cursor::new(b"abcdef".to_vec()),
        interrupted: false,
        interrupted_seek: false,
    })
    .unwrap();
    let mut dst = [0; 4];
    source.read_exact_at(1, &mut dst).unwrap();
    assert_eq!(&dst, b"bcde");
    source.read_exact_at(0, &mut dst).unwrap();
    assert_eq!(&dst, b"abcd");
    source.read_exact_at(6, &mut []).unwrap();
    assert_eq!(
        source.read_exact_at(u64::MAX, &mut dst).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn cursor_source_propagates_incomplete_and_other_io_failures() {
    use froot::io::CursorSource;
    use std::io::{self, Cursor, Read, Seek, SeekFrom};
    struct FailingReader {
        inner: Cursor<&'static [u8]>,
        failure: io::ErrorKind,
    }
    impl Read for FailingReader {
        fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
            if self.inner.position() >= 2 {
                return if self.failure == io::ErrorKind::UnexpectedEof {
                    Ok(0)
                } else {
                    Err(self.failure.into())
                };
            }
            self.inner.read(&mut dst[..1])
        }
    }
    impl Seek for FailingReader {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.inner.seek(position)
        }
    }
    for failure in [
        io::ErrorKind::UnexpectedEof,
        io::ErrorKind::PermissionDenied,
    ] {
        let source = CursorSource::new(FailingReader {
            inner: Cursor::new(b"abcdef"),
            failure,
        })
        .unwrap();
        assert_eq!(
            source.read_exact_at(0, &mut [0; 4]).unwrap_err().kind(),
            failure
        );
    }
}

#[test]
fn cloned_cursors_serialize_concurrent_short_reads() {
    use froot::io::CursorSource;
    use std::io::{self, Cursor, Read, Seek, SeekFrom};
    use std::sync::Barrier;

    struct OneByte(Cursor<&'static [u8]>);
    impl Read for OneByte {
        fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
            std::thread::yield_now();
            self.0.read(&mut dst[..1])
        }
    }
    impl Seek for OneByte {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.0.seek(position)
        }
    }

    let source = CursorSource::new(OneByte(Cursor::new(b"abcdef"))).unwrap();
    let start = Barrier::new(2);
    std::thread::scope(|scope| {
        for (offset, expected) in [(0, b"abc"), (3, b"def")] {
            let source = source.clone();
            let start = &start;
            scope.spawn(move || {
                start.wait();
                for _ in 0..100 {
                    let mut dst = [0; 3];
                    source.read_exact_at(offset, &mut dst).unwrap();
                    assert_eq!(&dst, expected);
                }
            });
        }
    });
}

#[test]
fn poisoned_cursor_errors_are_shared_by_cloned_handles_but_empty_reads_succeed() {
    use froot::io::CursorSource;
    use std::io::{self, Cursor, Read, Seek, SeekFrom};

    struct PanickingReader(Cursor<&'static [u8]>);
    impl Read for PanickingReader {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("injected reader panic");
        }
    }
    impl Seek for PanickingReader {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.0.seek(position)
        }
    }

    let source = CursorSource::new(PanickingReader(Cursor::new(b"abcdef"))).unwrap();
    let alias = source.clone();
    assert!(std::panic::catch_unwind(|| source.read_exact_at(1, &mut [0])).is_err());
    let error = alias.read_exact_at(1, &mut [0]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert!(error.to_string().contains("cursor lock poisoned"));
    alias.read_exact_at(6, &mut []).unwrap();
    assert_eq!(
        alias.read_exact_at(7, &mut []).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn memory_source_captures_length_and_reports_detectable_truncation() {
    use std::cell::Cell;
    struct ChangingMemory(Cell<usize>);
    impl AsRef<[u8]> for ChangingMemory {
        fn as_ref(&self) -> &[u8] {
            let calls = self.0.get();
            self.0.set(calls + 1);
            if calls == 0 { b"abcdef" } else { b"ab" }
        }
    }
    let source = MemorySource::new(ChangingMemory(Cell::new(0)));
    assert_eq!(source.len(), 6);
    assert_eq!(source.len(), 6);
    assert_eq!(
        source.read_exact_at(0, &mut [0; 4]).unwrap_err().kind(),
        std::io::ErrorKind::UnexpectedEof
    );
    source.read_exact_at(6, &mut []).unwrap();
}

#[test]
fn file_reads_are_independent_and_detect_truncation() {
    use froot::io::CursorSource;
    use std::fs::OpenOptions;
    use std::io::Write;
    let path = std::env::temp_dir().join(format!("froot-source-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .read(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    file.write_all(b"abcdef").unwrap();
    let source = FileSource::new(file.try_clone().unwrap()).unwrap();
    let cursor = CursorSource::new(file.try_clone().unwrap()).unwrap();
    let cursor_alias = cursor.clone();
    std::thread::scope(|scope| {
        for (offset, expected) in [(0, b"abc"), (3, b"def")] {
            let source = &source;
            scope.spawn(move || {
                let mut bytes = [0; 3];
                source.read_exact_at(offset, &mut bytes).unwrap();
                assert_eq!(&bytes, expected);
            });
        }
    });
    file.set_len(2).unwrap();
    assert_eq!(
        source.read_exact_at(0, &mut [0; 3]).unwrap_err().kind(),
        std::io::ErrorKind::UnexpectedEof
    );
    source.read_exact_at(6, &mut []).unwrap();
    assert!(source.read_exact_at(u64::MAX, &mut [0]).is_err());
    assert_eq!(cursor_alias.len(), 6);
    assert_eq!(
        cursor_alias
            .read_exact_at(0, &mut [0; 3])
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::UnexpectedEof
    );
    let mut retained = [0; 2];
    cursor.read_exact_at(0, &mut retained).unwrap();
    assert_eq!(&retained, b"ab");
    cursor_alias.read_exact_at(6, &mut []).unwrap();
    assert_eq!(
        cursor_alias.read_exact_at(7, &mut []).unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );
    std::fs::remove_file(path).unwrap();
}
