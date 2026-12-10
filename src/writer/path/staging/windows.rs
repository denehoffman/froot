use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::Path;

const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_ID_INFO_CLASS: i32 = 18;

#[repr(C)]
#[derive(Default, PartialEq, Eq)]
struct FileId {
    volume: u64,
    identifier: [u8; 16],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandleEx(
        file: *mut c_void,
        class: i32,
        information: *mut c_void,
        bytes: u32,
    ) -> i32;
}

pub(super) fn open_directory(path: &Path) -> io::Result<File> {
    open_for_identity(path, true)
}

pub(super) fn same_file_at(file: &File, path: &Path, follow: bool) -> io::Result<bool> {
    let candidate = open_for_identity(path, follow)?;
    Ok(identity(file)? == identity(&candidate)?)
}

fn open_for_identity(path: &Path, follow: bool) -> io::Result<File> {
    let flags = BACKUP_SEMANTICS | if follow { 0 } else { OPEN_REPARSE_POINT };
    OpenOptions::new()
        .access_mode(0)
        .custom_flags(flags)
        .open(path)
}

fn identity(file: &File) -> io::Result<FileId> {
    let mut identity = FileId::default();
    // The borrowed handle stays open and the writable buffer is FILE_ID_INFO.
    let result = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FILE_ID_INFO_CLASS,
            (&mut identity as *mut FileId).cast(),
            size_of::<FileId>() as u32,
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(identity)
}
