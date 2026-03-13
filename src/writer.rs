use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::raw::file::{DEFAULT_FILE_BEGIN, FileHeader};
use crate::{Error, ErrorContext, Result};

const SMALL_KEY_VERSION: u16 = 4;
const EMPTY_ROOT_DIRECTORY_VERSION: u16 = 5;
const SMALL_KEY_FIXED_BYTES: u16 = 26;
const EMPTY_STREAMER_INFO_KEY_LEN: u16 = 64;
const EMPTY_STREAMER_INFO_PAYLOAD_LEN: u32 = 21;
const EMPTY_STREAMER_INFO_NBYTES: u32 = 85;
const EMPTY_KEYS_PAYLOAD_LEN: u32 = 4;
const EMPTY_FREE_PAYLOAD_LEN: u32 = 10;
const EMPTY_FREE_TRAILER: [u8; 4] = [0x77, 0x35, 0x94, 0x00];
const FILE_CLASS_NAME: &str = "TFile";
const STREAMER_LIST_CLASS_NAME: &str = "TList";
const STREAMER_LIST_NAME: &str = "StreamerInfo";
const STREAMER_LIST_TITLE: &str = "Doubly linked list";
const EMPTY_STREAMER_INFO_PAYLOAD: [u8; 21] = [
    0x40, 0x00, 0x00, 0x11, 0x00, 0x05, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00,
];
const UUID_PREFIX: [u8; 2] = [0x00, 0x01];

struct KeyRecord<'a> {
    nbytes: u32,
    objlen: u32,
    key_len: u16,
    seek_key: u32,
    seek_pdir: u32,
    class_name: &'a str,
    name: &'a [u8],
    title: &'a [u8],
    payload: &'a [u8],
    datime: u32,
}

pub(crate) fn write_empty_root_file(path: &Path) -> Result<()> {
    let name = path.to_string_lossy();
    let name_bytes = name.as_bytes();
    let name_len = u16::try_from(name_bytes.len()).unwrap_or(u16::MAX);
    let datime = packed_root_datetime_now();

    let file_key_len = SMALL_KEY_FIXED_BYTES
        .checked_add(tstring_size(FILE_CLASS_NAME))
        .and_then(|size| size.checked_add(tstring_size_bytes(name_bytes.len())))
        .and_then(|size| size.checked_add(tstring_size("")))
        .unwrap_or(u16::MAX);
    let file_objlen = 62_u32.saturating_add(u32::from(name_len));
    let file_nbytes = u32::from(file_key_len).saturating_add(file_objlen);

    let seek_info = u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes));
    let seek_keys = seek_info.saturating_add(u64::from(EMPTY_STREAMER_INFO_NBYTES));

    let keys_key_len = file_key_len;
    let keys_nbytes = u32::from(keys_key_len).saturating_add(EMPTY_KEYS_PAYLOAD_LEN);
    let nbytes_name = 36_u32.saturating_add(u32::from(name_len).saturating_mul(2));

    let seek_free = seek_keys.saturating_add(u64::from(keys_nbytes));
    let free_key_len = file_key_len;
    let nbytes_free = u32::from(free_key_len).saturating_add(EMPTY_FREE_PAYLOAD_LEN);
    let end = seek_free.saturating_add(u64::from(nbytes_free));

    let uuid = make_uuid(path);
    let header = FileHeader::for_empty_file(
        end,
        seek_free,
        nbytes_free,
        1,
        nbytes_name,
        seek_info,
        EMPTY_STREAMER_INFO_NBYTES,
        uuid,
    );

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
        write_zeros(&mut file, begin - header_size, path)?;
    }

    let file_payload = file_payload(
        name_bytes,
        keys_nbytes,
        nbytes_name,
        u32::try_from(seek_keys).unwrap_or(u32::MAX),
        uuid,
        file_objlen,
        datime,
    );
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: file_nbytes,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: DEFAULT_FILE_BEGIN,
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: EMPTY_STREAMER_INFO_NBYTES,
            objlen: EMPTY_STREAMER_INFO_PAYLOAD_LEN,
            key_len: EMPTY_STREAMER_INFO_KEY_LEN,
            seek_key: u32::try_from(seek_info).unwrap_or(u32::MAX),
            seek_pdir: DEFAULT_FILE_BEGIN,
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            payload: &EMPTY_STREAMER_INFO_PAYLOAD,
            datime,
        },
        path,
    )?;

    let zero_keys = 0_u32.to_be_bytes();
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: keys_nbytes,
            objlen: EMPTY_KEYS_PAYLOAD_LEN,
            key_len: keys_key_len,
            seek_key: u32::try_from(seek_keys).unwrap_or(u32::MAX),
            seek_pdir: DEFAULT_FILE_BEGIN,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            payload: &zero_keys,
            datime,
        },
        path,
    )?;

    let free_payload = free_payload(end);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: nbytes_free,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: u32::try_from(seek_free).unwrap_or(u32::MAX),
            seek_pdir: DEFAULT_FILE_BEGIN,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

fn file_payload(
    name: &[u8],
    nbytes_keys: u32,
    nbytes_name: u32,
    seek_keys: u32,
    uuid: [u8; 18],
    payload_len: u32,
    datime: u32,
) -> Vec<u8> {
    let mut payload = Vec::with_capacity(usize::try_from(payload_len).unwrap_or(0));
    append_tstring(&mut payload, name);
    append_tstring(&mut payload, b"");
    payload.extend_from_slice(&EMPTY_ROOT_DIRECTORY_VERSION.to_be_bytes());
    payload.extend_from_slice(&datime.to_be_bytes());
    payload.extend_from_slice(&datime.to_be_bytes());
    payload.extend_from_slice(&nbytes_keys.to_be_bytes());
    payload.extend_from_slice(&nbytes_name.to_be_bytes());
    payload.extend_from_slice(&DEFAULT_FILE_BEGIN.to_be_bytes());
    payload.extend_from_slice(&0_u32.to_be_bytes());
    payload.extend_from_slice(&seek_keys.to_be_bytes());
    payload.extend_from_slice(&uuid);

    let payload_target = usize::try_from(payload_len).unwrap_or(0);
    if payload_target > payload.len() {
        payload.resize(payload_target, 0);
    }

    payload
}

fn free_payload(end: u64) -> [u8; 10] {
    let mut payload = [0_u8; 10];
    payload[0..2].copy_from_slice(&UUID_PREFIX);
    payload[2..6].copy_from_slice(&u32::try_from(end).unwrap_or(u32::MAX).to_be_bytes());
    payload[6..10].copy_from_slice(&EMPTY_FREE_TRAILER);
    payload
}

fn write_key_record(writer: &mut impl Write, record: KeyRecord<'_>, path: &Path) -> Result<()> {
    writer
        .write_all(&record.nbytes.to_be_bytes())
        .and_then(|_| writer.write_all(&SMALL_KEY_VERSION.to_be_bytes()))
        .and_then(|_| writer.write_all(&record.objlen.to_be_bytes()))
        .and_then(|_| writer.write_all(&record.datime.to_be_bytes()))
        .and_then(|_| writer.write_all(&record.key_len.to_be_bytes()))
        .and_then(|_| writer.write_all(&1_u16.to_be_bytes()))
        .and_then(|_| writer.write_all(&record.seek_key.to_be_bytes()))
        .and_then(|_| writer.write_all(&record.seek_pdir.to_be_bytes()))
        .and_then(|_| write_tstring(writer, record.class_name.as_bytes()))
        .and_then(|_| write_tstring(writer, record.name))
        .and_then(|_| write_tstring(writer, record.title))
        .and_then(|_| writer.write_all(record.payload))
        .map_err(|source| Error::io(source, file_context(path)))
}

fn write_tstring(writer: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
    match u8::try_from(bytes.len()) {
        Ok(len) if len < u8::MAX => writer.write_all(&[len])?,
        _ => {
            writer.write_all(&[u8::MAX])?;
            writer.write_all(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes())?;
        }
    }
    writer.write_all(bytes)
}

fn append_tstring(buffer: &mut Vec<u8>, bytes: &[u8]) {
    match u8::try_from(bytes.len()) {
        Ok(len) if len < u8::MAX => buffer.push(len),
        _ => {
            buffer.push(u8::MAX);
            buffer.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
        }
    }
    buffer.extend_from_slice(bytes);
}

fn tstring_size(value: &str) -> u16 {
    tstring_size_bytes(value.len())
}

fn tstring_size_bytes(len: usize) -> u16 {
    let prefix = if u8::try_from(len).is_ok_and(|value| value < u8::MAX) {
        1usize
    } else {
        5usize
    };
    u16::try_from(prefix.saturating_add(len)).unwrap_or(u16::MAX)
}

fn write_zeros(writer: &mut impl Write, len: usize, path: &Path) -> Result<()> {
    writer
        .write_all(&vec![0; len])
        .map_err(|source| Error::io(source, file_context(path)))
}

fn make_uuid(path: &Path) -> [u8; 18] {
    let mut uuid = [0_u8; 18];
    uuid[0..2].copy_from_slice(&UUID_PREFIX);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seed = nanos ^ u128::from(std::process::id());
    let path_hash = path
        .to_string_lossy()
        .bytes()
        .fold(0_u128, |acc, byte| acc.rotate_left(5) ^ u128::from(byte));
    let mixed = seed ^ path_hash.rotate_left(17);
    uuid[2..10].copy_from_slice(&u64::try_from(mixed >> 64).unwrap_or(0).to_be_bytes());
    uuid[10..18].copy_from_slice(
        &u64::try_from(mixed & u128::from(u64::MAX))
            .unwrap_or(0)
            .to_be_bytes(),
    );
    uuid
}

fn packed_root_datetime_now() -> u32 {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_seconds = duration.as_secs();
    let days = i64::try_from(total_seconds / 86_400).unwrap_or(i64::MAX);
    let seconds_of_day = u32::try_from(total_seconds % 86_400).unwrap_or(0);

    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    let year_field = year.saturating_sub(1995).max(0);

    (u32::try_from(year_field).unwrap_or(0) << 26)
        | (month << 22)
        | (day << 17)
        | (hour << 12)
        | (minute << 6)
        | second
}

fn civil_from_days(days_since_unix_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = i32::try_from(yoe + era * 400).unwrap_or(0);
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(mp + if mp < 10 { 3 } else { -9 }).unwrap_or(1);
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

fn file_context(path: &Path) -> ErrorContext {
    ErrorContext::default().with_file_path(path.to_path_buf())
}
