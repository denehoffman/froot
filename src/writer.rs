use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use crate::raw::file::{DEFAULT_FILE_BEGIN, FileHeader, directory_header_size};
use crate::{Error, ErrorContext, Result};

const EMPTY_ROOT_DIRECTORY_VERSION: u16 = 5;
const EMPTY_ROOT_NAME_RECORD_BYTES: u32 = 96;

pub(crate) fn write_empty_root_file(path: &Path) -> Result<()> {
    let directory_bytes = directory_header_size(crate::raw::file::DEFAULT_FILE_VERSION);
    let total_size = u64::from(DEFAULT_FILE_BEGIN)
        + u64::from(EMPTY_ROOT_NAME_RECORD_BYTES)
        + u64::try_from(directory_bytes).unwrap_or(u64::MAX);
    let header = FileHeader::for_empty_file(total_size, EMPTY_ROOT_NAME_RECORD_BYTES);

    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|source| Error::io(source, file_context(path)))?;

    header
        .write_to(&mut file)
        .map_err(|source| Error::io(source, file_context(path)))?;

    let header_size = 63usize;
    let begin = usize::try_from(DEFAULT_FILE_BEGIN).unwrap_or(0);
    if begin > header_size {
        file.write_all(&vec![0; begin - header_size])
            .map_err(|source| Error::io(source, file_context(path)))?;
    }

    file.write_all(&vec![
        0;
        usize::try_from(EMPTY_ROOT_NAME_RECORD_BYTES)
            .unwrap_or(0)
    ])
    .map_err(|source| Error::io(source, file_context(path)))?;

    let mut directory = vec![0_u8; directory_bytes];
    directory[0..2].copy_from_slice(&EMPTY_ROOT_DIRECTORY_VERSION.to_be_bytes());
    directory[10..14].copy_from_slice(&0_u32.to_be_bytes());
    directory[14..18].copy_from_slice(&EMPTY_ROOT_NAME_RECORD_BYTES.to_be_bytes());
    directory[18..22].copy_from_slice(&DEFAULT_FILE_BEGIN.to_be_bytes());
    directory[22..26].copy_from_slice(&0_u32.to_be_bytes());
    directory[26..30].copy_from_slice(&0_u32.to_be_bytes());

    file.write_all(&directory)
        .map_err(|source| Error::io(source, file_context(path)))?;

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

fn file_context(path: &Path) -> ErrorContext {
    ErrorContext::default().with_file_path(path.to_path_buf())
}
