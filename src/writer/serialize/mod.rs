use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::codec::{
    BranchValueCodec, BranchValueWriteContext, KeyedRootCodec, RootKeyedObjectEncoder,
    RootObjectEncoder, RootValueCodec, ValueWriteContext,
};
use crate::dynamic::{DynamicObject, DynamicValue};
use crate::object::ToBranchValue;
use crate::raw::file::{DEFAULT_FILE_BEGIN, FileHeader};
use crate::rootio::classes::tree::{
    BranchBasketInfo, ObjectBranchSpec, PrimitiveBranchSpec, TBasketHeaderV3, TBranchElementV10,
    TBranchObjectV1, TBranchV13, TTreeV20, TreeBranchRecord,
};
use crate::rootio::encode_framed_object;
use crate::rootio::streamer::{
    StreamerElementSchemaKind, StreamerRegistry, dynamic_writer_streamer_info_payload,
    dynamic_writer_streamer_registry, tree_and_dynamic_writer_streamer_info_payload,
    tree_writer_streamer_info_payload,
};
use crate::rootio::write::{
    append_tstring, frame_bytes, tstring_size, tstring_size_bytes, write_f32, write_f64, write_i16,
    write_i32, write_i64, write_u16, write_u32, write_u64,
};
use crate::tree::write::private as tree_private;
use crate::tree::{
    Jagged, JaggedBranchType, PrimitiveKind, StringKind, TreeBranchType, TreeEntry, TreeWriter,
};
use crate::value::CollectionObject;
use crate::{Error, ErrorContext, ExpectedType, FoundType, Result, UnsupportedKind};

use super::path::{branch_context, file_context, tree_context};
use super::pending::{
    PendingBranch, PendingBranchStorage, PendingContent, PendingDirectory, PendingObject,
    PendingTree, PendingWritableObject,
};

const SMALL_KEY_VERSION: u16 = 4;
const LARGE_KEY_VERSION: u16 = 1004;
const EMPTY_ROOT_DIRECTORY_VERSION: u16 = 5;
const SMALL_KEY_FIXED_BYTES: u16 = 26;
const LARGE_KEY_FIXED_BYTES: u16 = 34;
const TBASKET_FIXED_BYTES: u16 = 19;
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
const BRANCH_BITS_OBJECT: u32 = 0x0010_1000;
const BRANCH_BITS_ANY: u32 = 0x0012_0000;

struct KeyRecord<'a> {
    nbytes: u32,
    version: u16,
    objlen: u32,
    key_len: u16,
    seek_key: u64,
    seek_pdir: u64,
    class_name: &'a str,
    name: &'a [u8],
    title: &'a [u8],
    extra_header: &'a [u8],
    payload: &'a [u8],
    datime: u32,
}

#[derive(Debug)]
struct OwnedKeyRecord {
    nbytes: u32,
    version: u16,
    objlen: u32,
    key_len: u16,
    seek_key: u64,
    seek_pdir: u64,
    class_name: String,
    name: Vec<u8>,
    title: Vec<u8>,
    extra_header: Vec<u8>,
    datime: u32,
}

type SerializedObjectRecord = (OwnedKeyRecord, Vec<u8>, Vec<u8>);

struct BuiltTreeRecords {
    baskets: Vec<BranchBasket>,
    record: OwnedKeyRecord,
    payload: Vec<u8>,
    header: Vec<u8>,
}

struct BuiltDirectoryRecords {
    directory_record: OwnedKeyRecord,
    directory_payload: Vec<u8>,
    directory_header: Vec<u8>,
    tree: Option<BuiltTreeRecords>,
    objects: Vec<SerializedObjectRecord>,
    directories: Vec<BuiltDirectoryRecords>,
    keys_record: OwnedKeyRecord,
    keys_payload: Vec<u8>,
}

mod root_file;
mod tree;
mod value;

use self::tree::BranchBasket;

pub(in crate::writer) use self::root_file::{
    write_empty_root_file, write_objects_root_file, write_root_file_with_directories,
    write_tree_and_objects_root_file, write_tree_root_file,
};
pub(crate) use self::tree::EntryValue;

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

fn directory_payload(
    nbytes_keys: u32,
    nbytes_name: u32,
    seek_dir: u32,
    seek_parent: u32,
    seek_keys: u32,
    uuid: [u8; 18],
    datime: u32,
) -> Vec<u8> {
    let mut payload = Vec::with_capacity(60);
    payload.extend_from_slice(&EMPTY_ROOT_DIRECTORY_VERSION.to_be_bytes());
    payload.extend_from_slice(&datime.to_be_bytes());
    payload.extend_from_slice(&datime.to_be_bytes());
    payload.extend_from_slice(&nbytes_keys.to_be_bytes());
    payload.extend_from_slice(&nbytes_name.to_be_bytes());
    payload.extend_from_slice(&seek_dir.to_be_bytes());
    payload.extend_from_slice(&seek_parent.to_be_bytes());
    payload.extend_from_slice(&seek_keys.to_be_bytes());
    payload.extend_from_slice(&uuid);
    payload.resize(60, 0);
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
        .write_all(&serialize_key_header(&record))
        .and_then(|_| writer.write_all(record.extra_header))
        .and_then(|_| writer.write_all(record.payload))
        .map_err(|source| Error::io(source, file_context(path)))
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

fn branch_found_type(branch: &PendingBranch) -> String {
    match &branch.storage {
        PendingBranchStorage::Primitive(primitive) => {
            if primitive.len == 1 {
                primitive.primitive.type_name().to_owned()
            } else {
                format!("{}[{}]", primitive.primitive.type_name(), primitive.len)
            }
        }
        PendingBranchStorage::JaggedPrimitive(jagged) => {
            format!(
                "{}[{}]",
                jagged.primitive.type_name(),
                jagged.count_branch_name
            )
        }
        PendingBranchStorage::String(string) => string.kind.type_name().to_owned(),
        PendingBranchStorage::Object(object) => object.prototype.class_name().to_owned(),
        PendingBranchStorage::Clones(clones) => {
            format!("TClonesArray<{}>", clones.prototype.class_name())
        }
    }
}

fn key_record_nbytes(
    version: u16,
    class_name: &str,
    name: &[u8],
    title: &[u8],
    extra_header: &[u8],
    payload: &[u8],
) -> u32 {
    u32::from(key_header_len(
        version,
        class_name,
        name,
        title,
        extra_header,
    ))
    .saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX))
}

fn key_header_len(
    version: u16,
    class_name: &str,
    name: &[u8],
    title: &[u8],
    extra_header: &[u8],
) -> u16 {
    let fixed = if version > 1000 {
        LARGE_KEY_FIXED_BYTES
    } else {
        SMALL_KEY_FIXED_BYTES
    };

    fixed
        .checked_add(tstring_size(class_name))
        .and_then(|size| size.checked_add(tstring_size_bytes(name.len())))
        .and_then(|size| size.checked_add(tstring_size_bytes(title.len())))
        .and_then(|size| size.checked_add(u16::try_from(extra_header.len()).unwrap_or(u16::MAX)))
        .unwrap_or(u16::MAX)
}

fn serialize_key_header(record: &KeyRecord<'_>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(usize::from(record.key_len));
    let cycle = if record.class_name == "TBasket" { 0 } else { 1 };
    write_u32(&mut bytes, record.nbytes);
    write_u16(&mut bytes, record.version);
    write_u32(&mut bytes, record.objlen);
    write_u32(&mut bytes, record.datime);
    write_u16(&mut bytes, record.key_len);
    write_u16(&mut bytes, cycle);
    if record.version > 1000 {
        write_u64(&mut bytes, record.seek_key);
        write_u64(&mut bytes, record.seek_pdir);
    } else {
        write_u32(
            &mut bytes,
            u32::try_from(record.seek_key).unwrap_or(u32::MAX),
        );
        write_u32(
            &mut bytes,
            u32::try_from(record.seek_pdir).unwrap_or(u32::MAX),
        );
    }
    append_tstring(&mut bytes, record.class_name.as_bytes());
    append_tstring(&mut bytes, record.name);
    append_tstring(&mut bytes, record.title);
    bytes
}
