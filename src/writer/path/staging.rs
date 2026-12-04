use super::{ReplacePolicy, path_io};
use crate::{
    CancellationToken, Durability, Error, ErrorKind, MemoryBudget, Reservation, cancellation,
};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const LINUX_PATH_MAX: usize = 4096;

#[derive(Clone)]
pub(super) struct StagingFile(Rc<File>);

impl Write for StagingFile {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}

impl Seek for StagingFile {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        (&*self.0).seek(position)
    }
}

pub(super) struct Staging {
    target: PathBuf,
    directory: File,
    anchor: PathBuf,
    name: OsString,
    file: StagingFile,
    owned: bool,
    cleanup_on_drop: bool,
    cancellation: Option<CancellationToken>,
    _charge: Reservation,
    #[cfg(all(test, target_os = "linux"))]
    pub(super) faults: Faults,
}

#[cfg(all(test, target_os = "linux"))]
#[derive(Default)]
pub(super) struct Faults {
    pub(super) file_sync: Option<io::Error>,
    pub(super) publish: Option<io::Error>,
    pub(super) cleanup: Option<io::Error>,
    pub(super) directory_sync: Option<io::Error>,
    pub(super) cancel_after_file_sync: bool,
    pub(super) cancel_after_publish: bool,
}

impl Staging {
    pub(super) fn create(
        path: &Path,
        budget: &MemoryBudget,
        cancellation: Option<CancellationToken>,
    ) -> Result<Self, Error> {
        let filename = literal_filename(path)
            .ok_or_else(|| Error::codec(ErrorKind::InvalidRequest, "invalid output filename"))?;
        if path.as_os_str().len() >= LINUX_PATH_MAX {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "output path is too long",
            ));
        }
        // Allow for the saved target, temporary syscall paths, and procfs
        // readlink storage even when the parent has moved since opening.
        let charge = budget.reserve_at(
            (size_of::<Self>()
                + size_of::<File>()
                + 2 * size_of::<usize>()
                + 4 * LINUX_PATH_MAX
                + 256) as u64,
            "path publication workspace",
            0,
        )?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        cancellation::check(cancellation.as_ref(), "resolving output directory", 0)?;
        let parent = fs::canonicalize(parent)
            .map_err(|cause| path_io("resolving output directory", cause))?;
        let mut target = PathBuf::with_capacity(parent.as_os_str().len() + 1 + filename.len());
        target.push(&parent);
        target.push(filename);
        if target.as_os_str().len() >= LINUX_PATH_MAX {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "resolved output path is too long",
            ));
        }
        // The trailing dot makes the kernel resolve the parent as a directory.
        cancellation::check(cancellation.as_ref(), "opening output directory", 0)?;
        let directory = File::open(parent.join("."))
            .map_err(|cause| path_io("opening output directory", cause))?;
        drop(parent);
        cancellation::check(cancellation.as_ref(), "identifying output directory", 0)?;
        let metadata = directory
            .metadata()
            .map_err(|cause| path_io("identifying output directory", cause))?;
        let anchor = directory_anchor(&directory);
        cancellation::check(
            cancellation.as_ref(),
            "anchoring output directory through procfs",
            0,
        )?;
        let anchored = fs::metadata(&anchor).map_err(|cause| {
            let mut error = path_io("anchoring output directory through procfs", cause);
            error.kind = ErrorKind::Unsupported;
            error
        })?;
        if !same_inode(&metadata, &anchored) {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "output directory descriptor is unavailable through procfs",
            ));
        }
        for _ in 0..128 {
            cancellation::check(
                cancellation.as_ref(),
                "creating private output staging file",
                0,
            )?;
            let name = staging_name();
            if name == filename {
                continue;
            }
            match create_private(&anchor.join(&name)) {
                Ok(file) => {
                    return Ok(Self {
                        target,
                        directory,
                        anchor,
                        name,
                        file: StagingFile(Rc::new(file)),
                        owned: true,
                        cleanup_on_drop: true,
                        cancellation,
                        _charge: charge,
                        #[cfg(all(test, target_os = "linux"))]
                        faults: Faults::default(),
                    });
                }
                Err(cause) if cause.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(cause) => return Err(path_io("creating private output staging file", cause)),
            }
        }
        Err(path_io(
            "creating private output staging file",
            io::Error::from(io::ErrorKind::AlreadyExists),
        ))
    }

    pub(super) fn file(&self) -> StagingFile {
        self.file.clone()
    }

    pub(super) fn target(&self) -> &Path {
        &self.target
    }

    pub(super) fn staging_path(&self) -> Option<PathBuf> {
        self.owned.then(|| {
            fs::read_link(&self.anchor)
                .map(|mut directory| {
                    directory.push(&self.name);
                    directory
                })
                .unwrap_or_else(|_| self.target.with_file_name(&self.name))
        })
    }

    pub(super) fn check_durability(&self, durability: Durability) -> Result<(), Error> {
        self.check_cancelled("opening output staging file")?;
        if durability != Durability::Flushed {
            self.file.0.sync_all().map_err(|cause| {
                sync_probe_error("checking output file synchronization support", cause)
            })?;
        }
        if durability == Durability::Published {
            self.check_cancelled("checking output directory synchronization support")?;
            self.directory.sync_all().map_err(|cause| {
                sync_probe_error("checking output directory synchronization support", cause)
            })?;
        }
        self.check_cancelled("opening output staging file")
    }

    pub(super) fn check_cancelled(&self, context: &'static str) -> Result<(), Error> {
        cancellation::check(self.cancellation.as_ref(), context, 0)
    }

    pub(super) fn sync_file(&mut self) -> io::Result<()> {
        cancellation::check_io(self.cancellation.as_ref())?;
        #[cfg(all(test, target_os = "linux"))]
        if let Some(error) = self.faults.file_sync.take() {
            return Err(error);
        }
        self.file.0.sync_all()?;
        #[cfg(all(test, target_os = "linux"))]
        if self.faults.cancel_after_file_sync {
            self.cancellation
                .as_ref()
                .expect("injected cancellation token")
                .cancel();
        }
        Ok(())
    }

    pub(super) fn sync_directory(&mut self) -> io::Result<()> {
        cancellation::check_io(self.cancellation.as_ref())?;
        #[cfg(all(test, target_os = "linux"))]
        if let Some(error) = self.faults.directory_sync.take() {
            return Err(error);
        }
        self.directory.sync_all()
    }

    pub(super) fn publish(&mut self, policy: ReplacePolicy) -> io::Result<()> {
        cancellation::check_io(self.cancellation.as_ref())?;
        #[cfg(all(test, target_os = "linux"))]
        if let Some(error) = self.faults.publish.take() {
            return Err(error);
        }

        let expected = self.directory.metadata()?;
        let parent = self.target.parent().expect("absolute output path");
        cancellation::check_io(self.cancellation.as_ref())?;
        if !same_inode(&expected, &fs::metadata(parent)?) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "output directory changed before publication",
            ));
        }
        cancellation::check_io(self.cancellation.as_ref())?;
        let source = self.owned_name()?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "private staging file disappeared before publication",
            )
        })?;
        let target = self
            .anchor
            .join(self.target.file_name().expect("output filename"));
        cancellation::check_io(self.cancellation.as_ref())?;
        match policy {
            ReplacePolicy::RefuseExisting => fs::hard_link(source, target)?,
            ReplacePolicy::ReplaceExisting => {
                fs::rename(source, target)?;
                self.owned = false;
            }
        }
        #[cfg(all(test, target_os = "linux"))]
        if self.faults.cancel_after_publish {
            self.cancellation
                .as_ref()
                .expect("injected cancellation token")
                .cancel();
        }
        Ok(())
    }

    pub(super) fn close(&mut self, retain: bool) -> io::Result<Option<PathBuf>> {
        // A terminal caller reports any cleanup error and the retained path.
        // Drop must not retry and silently change that outcome afterward.
        self.cleanup_on_drop = false;
        if retain {
            self.owned_name()?;
            return Ok(self.staging_path());
        }
        self.remove_owned()?;
        Ok(None)
    }

    fn owned_name(&mut self) -> io::Result<Option<PathBuf>> {
        if !self.owned {
            return Ok(None);
        }
        let name = self.anchor.join(&self.name);
        let found = match fs::symlink_metadata(&name) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.owned = false;
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        if !same_inode(&self.file.0.metadata()?, &found) {
            self.owned = false;
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "private staging pathname has been replaced",
            ));
        }
        Ok(Some(name))
    }

    fn remove_owned(&mut self) -> io::Result<()> {
        let Some(name) = self.owned_name()? else {
            return Ok(());
        };
        #[cfg(all(test, target_os = "linux"))]
        if let Some(error) = self.faults.cleanup.take() {
            return Err(error);
        }
        match fs::remove_file(name) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        self.owned = false;
        Ok(())
    }
}

fn sync_probe_error(context: &'static str, cause: io::Error) -> Error {
    // Linux fsync reports EINVAL on descriptors whose filesystem cannot sync.
    let unsupported = cause.kind() == io::ErrorKind::InvalidInput;
    let mut error = path_io(context, cause);
    if unsupported {
        error.kind = ErrorKind::Unsupported;
    }
    error
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.cleanup_on_drop {
            let _ = self.remove_owned();
        }
    }
}

fn staging_name() -> OsString {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(".froot-stage-{}-{time}-{sequence}", std::process::id()).into()
}

#[cfg(target_os = "linux")]
fn literal_filename(path: &Path) -> Option<&OsStr> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    if bytes.contains(&0) {
        return None;
    }
    let name = bytes.rsplit(|&byte| byte == b'/').next()?;
    if matches!(name, b"" | b"." | b"..") {
        return None;
    }
    Some(OsStr::from_bytes(name))
}

#[cfg(not(target_os = "linux"))]
fn literal_filename(path: &Path) -> Option<&OsStr> {
    path.file_name()
}

#[cfg(target_os = "linux")]
fn directory_anchor(directory: &File) -> PathBuf {
    use std::os::fd::AsRawFd;
    PathBuf::from("/proc/self/fd").join(directory.as_raw_fd().to_string())
}

#[cfg(not(target_os = "linux"))]
fn directory_anchor(_: &File) -> PathBuf {
    unreachable!("Linux guard in PathWriter::create")
}

#[cfg(target_os = "linux")]
fn same_inode(left: &Metadata, right: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    left.dev() == right.dev() && left.ino() == right.ino()
}

#[cfg(not(target_os = "linux"))]
fn same_inode(_: &Metadata, _: &Metadata) -> bool {
    unreachable!("Linux guard in PathWriter::create")
}

fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}
