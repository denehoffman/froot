use super::tree::{BranchBasket, BranchBasketContext, serialize_tree_payload};
use super::value::serialize_top_level_object;
use super::*;

struct ObjectWriteCodecs<'a> {
    user_streamers: &'a StreamerRegistry,
    user_encoders: &'a [Rc<dyn RootObjectEncoder>],
    user_keyed_encoders: &'a [Rc<dyn RootKeyedObjectEncoder>],
}

pub(in crate::writer) fn write_empty_root_file(path: &Path) -> Result<()> {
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
            version: SMALL_KEY_VERSION,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: u64::from(DEFAULT_FILE_BEGIN),
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: EMPTY_STREAMER_INFO_NBYTES,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_STREAMER_INFO_PAYLOAD_LEN,
            key_len: EMPTY_STREAMER_INFO_KEY_LEN,
            seek_key: seek_info,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            extra_header: b"",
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
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_KEYS_PAYLOAD_LEN,
            key_len: keys_key_len,
            seek_key: seek_keys,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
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
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: seek_free,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

pub(in crate::writer) fn write_tree_root_file(
    path: &Path,
    tree: &PendingTree,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<()> {
    if tree.branches.is_empty() {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing trees without declared branches",
            },
            context: Box::new(tree_context(path, &tree.name)),
        });
    }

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
    let nbytes_name = 36_u32.saturating_add(u32::from(name_len).saturating_mul(2));

    let mut next_offset = u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes));
    let mut branch_baskets = Vec::with_capacity(tree.branches.len());
    let basket_context = BranchBasketContext {
        path,
        tree_name: &tree.name,
        user_streamers,
        user_encoders,
    };
    for branch in &tree.branches {
        let basket = if tree.entry_count == 0 {
            BranchBasket::empty()
        } else {
            BranchBasket::new(
                branch,
                &basket_context,
                tree.entry_count,
                next_offset,
                u64::from(DEFAULT_FILE_BEGIN),
            )?
        };
        next_offset = next_offset.saturating_add(u64::from(basket.nbytes));
        branch_baskets.push(basket);
    }

    let tree_key_len = key_header_len(
        SMALL_KEY_VERSION,
        "TTree",
        tree.name.as_bytes(),
        tree.title.as_bytes(),
        b"",
    );
    let tree_payload = serialize_tree_payload(tree, &branch_baskets, tree_key_len, user_streamers)?;
    let tree_record = KeyRecord {
        nbytes: key_record_nbytes(
            SMALL_KEY_VERSION,
            "TTree",
            tree.name.as_bytes(),
            tree.title.as_bytes(),
            b"",
            &tree_payload,
        ),
        version: SMALL_KEY_VERSION,
        objlen: u32::try_from(tree_payload.len()).unwrap_or(u32::MAX),
        key_len: tree_key_len,
        seek_key: next_offset,
        seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
        class_name: "TTree",
        name: tree.name.as_bytes(),
        title: tree.title.as_bytes(),
        extra_header: b"",
        payload: &tree_payload,
        datime,
    };
    let tree_header = serialize_key_header(&tree_record);
    let tree_key_offset = next_offset;
    next_offset = next_offset.saturating_add(u64::from(tree_record.nbytes));

    let streamer_info_key_len = key_header_len(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
    );
    let mut dynamic_objects = Vec::new();
    collect_tree_dynamic_objects(&mut dynamic_objects, tree);
    let tree_streamer_info_payload = if dynamic_objects.is_empty() {
        tree_writer_streamer_info_payload().to_vec()
    } else {
        tree_and_dynamic_writer_streamer_info_payload(dynamic_objects.as_slice(), user_streamers)?
    };
    let streamer_info_nbytes = key_record_nbytes(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
        tree_streamer_info_payload.as_slice(),
    );
    let seek_info = next_offset;
    next_offset = next_offset.saturating_add(u64::from(streamer_info_nbytes));

    let keys_key_len = file_key_len;
    let keys_payload_len =
        EMPTY_KEYS_PAYLOAD_LEN.saturating_add(u32::try_from(tree_header.len()).unwrap_or(u32::MAX));
    let keys_nbytes = u32::from(keys_key_len).saturating_add(keys_payload_len);
    let seek_keys = next_offset;
    next_offset = next_offset.saturating_add(u64::from(keys_nbytes));

    let free_key_len = file_key_len;
    let nbytes_free = u32::from(free_key_len).saturating_add(EMPTY_FREE_PAYLOAD_LEN);
    let seek_free = next_offset;
    let end = seek_free.saturating_add(u64::from(nbytes_free));

    let uuid = make_uuid(path);
    let header = FileHeader::for_empty_file(
        end,
        seek_free,
        nbytes_free,
        1,
        nbytes_name,
        seek_info,
        streamer_info_nbytes,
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
            version: SMALL_KEY_VERSION,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: u64::from(DEFAULT_FILE_BEGIN),
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    for basket in &branch_baskets {
        if tree.entry_count == 0 {
            continue;
        }

        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: basket.nbytes,
                version: LARGE_KEY_VERSION,
                objlen: u32::try_from(basket.payload.len()).unwrap_or(u32::MAX),
                key_len: basket.key_len,
                seek_key: basket.seek_key,
                seek_pdir: basket.seek_pdir,
                class_name: "TBasket",
                name: basket.name.as_bytes(),
                title: tree.name.as_bytes(),
                extra_header: &basket.header,
                payload: &basket.payload,
                datime,
            },
            path,
        )?;
    }

    let tree_nbytes = tree_record.nbytes;
    write_key_record(&mut file, tree_record, path)?;

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: streamer_info_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: u32::try_from(tree_streamer_info_payload.len()).unwrap_or(u32::MAX),
            key_len: streamer_info_key_len,
            seek_key: seek_info,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            extra_header: b"",
            payload: tree_streamer_info_payload.as_slice(),
            datime,
        },
        path,
    )?;

    let mut keys_payload = Vec::with_capacity(usize::try_from(keys_payload_len).unwrap_or(0));
    keys_payload.extend_from_slice(&1_u32.to_be_bytes());
    keys_payload.extend_from_slice(&tree_header);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: keys_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: keys_payload_len,
            key_len: keys_key_len,
            seek_key: seek_keys,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &keys_payload,
            datime,
        },
        path,
    )?;

    let free_payload = free_payload(end);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: nbytes_free,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: seek_free,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    debug_assert_eq!(
        seek_keys,
        tree_key_offset
            .saturating_add(u64::from(tree_nbytes))
            .saturating_add(u64::from(streamer_info_nbytes))
    );

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

fn build_object_records(
    pending: &[PendingObject],
    start_offset: u64,
    seek_pdir: u64,
    datime: u32,
    codecs: &ObjectWriteCodecs<'_>,
) -> Result<Vec<SerializedObjectRecord>> {
    let mut next_offset = start_offset;
    let mut objects: Vec<SerializedObjectRecord> = Vec::with_capacity(pending.len());
    for pending_object in pending {
        let object = &pending_object.object;
        let key_name = pending_object.key_name.as_bytes();
        let key_title = pending_object.key_title.as_bytes();
        let payload = serialize_top_level_object(
            object,
            codecs.user_streamers,
            codecs.user_encoders,
            codecs.user_keyed_encoders,
        )?;
        let record = OwnedKeyRecord {
            nbytes: key_record_nbytes(
                SMALL_KEY_VERSION,
                object.class_name(),
                key_name,
                key_title,
                b"",
                &payload,
            ),
            version: SMALL_KEY_VERSION,
            objlen: u32::try_from(payload.len()).unwrap_or(u32::MAX),
            key_len: key_header_len(
                SMALL_KEY_VERSION,
                object.class_name(),
                key_name,
                key_title,
                b"",
            ),
            seek_key: next_offset,
            seek_pdir,
            class_name: object.class_name().to_owned(),
            name: key_name.to_vec(),
            title: key_title.to_vec(),
            extra_header: Vec::new(),
            datime,
        };
        let header = serialize_key_header(&KeyRecord {
            nbytes: record.nbytes,
            version: record.version,
            objlen: record.objlen,
            key_len: record.key_len,
            seek_key: record.seek_key,
            seek_pdir: record.seek_pdir,
            class_name: record.class_name.as_str(),
            name: record.name.as_slice(),
            title: record.title.as_slice(),
            extra_header: record.extra_header.as_slice(),
            payload: &payload,
            datime: record.datime,
        });
        next_offset = next_offset.saturating_add(u64::from(record.nbytes));
        objects.push((record, payload, header));
    }
    Ok(objects)
}

fn build_tree_records(
    tree: &PendingTree,
    path: &Path,
    start_offset: u64,
    seek_pdir: u64,
    datime: u32,
    codecs: &ObjectWriteCodecs<'_>,
) -> Result<Option<BuiltTreeRecords>> {
    let Some(tree) = Some(tree).filter(|tree| !tree.branches.is_empty()) else {
        return Ok(None);
    };

    let mut next_offset = start_offset;
    let mut branch_baskets = Vec::with_capacity(tree.branches.len());
    let basket_context = BranchBasketContext {
        path,
        tree_name: &tree.name,
        user_streamers: codecs.user_streamers,
        user_encoders: codecs.user_encoders,
    };
    for branch in &tree.branches {
        let basket = if tree.entry_count == 0 {
            BranchBasket::empty()
        } else {
            BranchBasket::new(
                branch,
                &basket_context,
                tree.entry_count,
                next_offset,
                seek_pdir,
            )?
        };
        next_offset = next_offset.saturating_add(u64::from(basket.nbytes));
        branch_baskets.push(basket);
    }

    let tree_key_len = key_header_len(
        SMALL_KEY_VERSION,
        "TTree",
        tree.name.as_bytes(),
        tree.title.as_bytes(),
        b"",
    );
    let tree_payload =
        serialize_tree_payload(tree, &branch_baskets, tree_key_len, codecs.user_streamers)?;
    let record = OwnedKeyRecord {
        nbytes: key_record_nbytes(
            SMALL_KEY_VERSION,
            "TTree",
            tree.name.as_bytes(),
            tree.title.as_bytes(),
            b"",
            &tree_payload,
        ),
        version: SMALL_KEY_VERSION,
        objlen: u32::try_from(tree_payload.len()).unwrap_or(u32::MAX),
        key_len: tree_key_len,
        seek_key: next_offset,
        seek_pdir,
        class_name: "TTree".to_owned(),
        name: tree.name.as_bytes().to_vec(),
        title: tree.title.as_bytes().to_vec(),
        extra_header: Vec::new(),
        datime,
    };
    let header = serialize_key_header(&KeyRecord {
        nbytes: record.nbytes,
        version: record.version,
        objlen: record.objlen,
        key_len: record.key_len,
        seek_key: record.seek_key,
        seek_pdir: record.seek_pdir,
        class_name: record.class_name.as_str(),
        name: record.name.as_slice(),
        title: record.title.as_slice(),
        extra_header: record.extra_header.as_slice(),
        payload: &tree_payload,
        datime: record.datime,
    });

    Ok(Some(BuiltTreeRecords {
        baskets: branch_baskets,
        record,
        payload: tree_payload,
        header,
    }))
}

fn build_directory_records(
    path: &Path,
    directory: &PendingDirectory,
    start_offset: u64,
    seek_parent: u64,
    datime: u32,
    codecs: &ObjectWriteCodecs<'_>,
) -> Result<BuiltDirectoryRecords> {
    let directory_key_len = key_header_len(
        SMALL_KEY_VERSION,
        "TDirectory",
        directory.name.as_bytes(),
        directory.title.as_bytes(),
        b"",
    );
    let empty_directory_payload = [0_u8; 60];
    let directory_record = OwnedKeyRecord {
        nbytes: key_record_nbytes(
            SMALL_KEY_VERSION,
            "TDirectory",
            directory.name.as_bytes(),
            directory.title.as_bytes(),
            b"",
            &empty_directory_payload,
        ),
        version: SMALL_KEY_VERSION,
        objlen: 60,
        key_len: directory_key_len,
        seek_key: start_offset,
        seek_pdir: seek_parent,
        class_name: "TDirectory".to_owned(),
        name: directory.name.as_bytes().to_vec(),
        title: directory.title.as_bytes().to_vec(),
        extra_header: Vec::new(),
        datime,
    };
    let directory_header = serialize_key_header(&KeyRecord {
        nbytes: directory_record.nbytes,
        version: directory_record.version,
        objlen: directory_record.objlen,
        key_len: directory_record.key_len,
        seek_key: directory_record.seek_key,
        seek_pdir: directory_record.seek_pdir,
        class_name: directory_record.class_name.as_str(),
        name: directory_record.name.as_slice(),
        title: directory_record.title.as_slice(),
        extra_header: directory_record.extra_header.as_slice(),
        payload: &empty_directory_payload,
        datime: directory_record.datime,
    });

    let tree = if let Some(tree) = directory.content.tree.as_ref() {
        build_tree_records(
            tree,
            path,
            start_offset.saturating_add(u64::from(directory_record.nbytes)),
            directory_record.seek_key,
            datime,
            codecs,
        )?
    } else {
        None
    };
    let objects_start = tree
        .as_ref()
        .map(|tree| {
            tree.record
                .seek_key
                .saturating_add(u64::from(tree.record.nbytes))
        })
        .unwrap_or_else(|| start_offset.saturating_add(u64::from(directory_record.nbytes)));
    let objects = build_object_records(
        &directory.content.objects,
        objects_start,
        directory_record.seek_key,
        datime,
        codecs,
    )?;

    let mut next_offset = objects
        .last()
        .map(|(record, _, _)| record.seek_key.saturating_add(u64::from(record.nbytes)))
        .or_else(|| {
            tree.as_ref().map(|tree| {
                tree.record
                    .seek_key
                    .saturating_add(u64::from(tree.record.nbytes))
            })
        })
        .unwrap_or_else(|| start_offset.saturating_add(u64::from(directory_record.nbytes)));

    let mut directories = Vec::with_capacity(directory.content.directories.len());
    for child in &directory.content.directories {
        let records = build_directory_records(
            path,
            child,
            next_offset,
            directory_record.seek_key,
            datime,
            codecs,
        )?;
        next_offset = records
            .keys_record
            .seek_key
            .saturating_add(u64::from(records.keys_record.nbytes));
        directories.push(records);
    }

    let keys_key_len = directory_key_len;
    let tree_header_len = tree
        .as_ref()
        .map(|tree| u32::try_from(tree.header.len()).unwrap_or(u32::MAX))
        .unwrap_or(0);
    let object_headers_len = objects.iter().fold(0_u32, |total, (_, _, header)| {
        total.saturating_add(u32::try_from(header.len()).unwrap_or(u32::MAX))
    });
    let directory_headers_len = directories.iter().fold(0_u32, |total, directory| {
        total.saturating_add(u32::try_from(directory.directory_header.len()).unwrap_or(u32::MAX))
    });
    let keys_payload_len = EMPTY_KEYS_PAYLOAD_LEN
        .saturating_add(tree_header_len)
        .saturating_add(object_headers_len);
    let keys_payload_len = keys_payload_len.saturating_add(directory_headers_len);
    let keys_nbytes = u32::from(keys_key_len).saturating_add(keys_payload_len);
    let seek_keys = next_offset;

    let directory_payload = directory_payload(
        keys_nbytes,
        u32::from(directory_key_len),
        u32::try_from(directory_record.seek_key).unwrap_or(u32::MAX),
        u32::try_from(seek_parent).unwrap_or(u32::MAX),
        u32::try_from(seek_keys).unwrap_or(u32::MAX),
        make_uuid(Path::new(&directory.name)),
        datime,
    );

    let mut keys_payload = Vec::with_capacity(usize::try_from(keys_payload_len).unwrap_or(0));
    keys_payload.extend_from_slice(
        &u32::try_from(usize::from(tree.is_some()) + objects.len() + directories.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    if let Some(tree) = &tree {
        keys_payload.extend_from_slice(&tree.header);
    }
    for (_, _, header) in &objects {
        keys_payload.extend_from_slice(header);
    }
    for directory in &directories {
        keys_payload.extend_from_slice(&directory.directory_header);
    }

    let keys_record = OwnedKeyRecord {
        nbytes: keys_nbytes,
        version: SMALL_KEY_VERSION,
        objlen: keys_payload_len,
        key_len: keys_key_len,
        seek_key: seek_keys,
        seek_pdir: directory_record.seek_key,
        class_name: "TDirectory".to_owned(),
        name: directory.name.as_bytes().to_vec(),
        title: directory.title.as_bytes().to_vec(),
        extra_header: Vec::new(),
        datime,
    };

    Ok(BuiltDirectoryRecords {
        directory_record,
        directory_payload,
        directory_header,
        tree,
        objects,
        directories,
        keys_record,
        keys_payload,
    })
}

pub(in crate::writer) fn write_objects_root_file(
    path: &Path,
    pending: &[PendingObject],
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
    user_keyed_encoders: &[Rc<dyn RootKeyedObjectEncoder>],
) -> Result<()> {
    if pending.is_empty() {
        return write_empty_root_file(path);
    }

    for object in pending {
        if object.key_name.is_empty() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing top-level objects without a key name",
                },
                context: Box::new(file_context(path)),
            });
        }
    }

    let codecs = ObjectWriteCodecs {
        user_streamers,
        user_encoders,
        user_keyed_encoders,
    };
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
    let nbytes_name = 36_u32.saturating_add(u32::from(name_len).saturating_mul(2));

    let objects = build_object_records(
        pending,
        u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes)),
        u64::from(DEFAULT_FILE_BEGIN),
        datime,
        &codecs,
    )?;

    let dynamic_objects: Vec<_> = pending
        .iter()
        .filter_map(|item| match &item.object {
            PendingWritableObject::Dynamic(object) => Some(object.clone()),
            PendingWritableObject::Collection(_) => None,
        })
        .collect();
    let tree_streamer_info_payload =
        dynamic_writer_streamer_info_payload(dynamic_objects.as_slice(), user_streamers)?;
    let streamer_info_key_len = key_header_len(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
    );
    let streamer_info_nbytes = key_record_nbytes(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
        &tree_streamer_info_payload,
    );
    let seek_info = objects
        .last()
        .map(|(record, _, _)| record.seek_key.saturating_add(u64::from(record.nbytes)))
        .unwrap_or(u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes)));

    let keys_key_len = file_key_len;
    let object_headers_len = objects.iter().fold(0_u32, |total, (_, _, header)| {
        total.saturating_add(u32::try_from(header.len()).unwrap_or(u32::MAX))
    });
    let keys_payload_len = EMPTY_KEYS_PAYLOAD_LEN.saturating_add(object_headers_len);
    let keys_nbytes = u32::from(keys_key_len).saturating_add(keys_payload_len);
    let seek_keys = seek_info.saturating_add(u64::from(streamer_info_nbytes));

    let free_key_len = file_key_len;
    let nbytes_free = u32::from(free_key_len).saturating_add(EMPTY_FREE_PAYLOAD_LEN);
    let seek_free = seek_keys.saturating_add(u64::from(keys_nbytes));
    let end = seek_free.saturating_add(u64::from(nbytes_free));

    let uuid = make_uuid(path);
    let header = FileHeader::for_empty_file(
        end,
        seek_free,
        nbytes_free,
        1,
        nbytes_name,
        seek_info,
        streamer_info_nbytes,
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
            version: SMALL_KEY_VERSION,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: u64::from(DEFAULT_FILE_BEGIN),
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    for (record, payload, _) in &objects {
        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: record.nbytes,
                version: record.version,
                objlen: record.objlen,
                key_len: record.key_len,
                seek_key: record.seek_key,
                seek_pdir: record.seek_pdir,
                class_name: record.class_name.as_str(),
                name: record.name.as_slice(),
                title: record.title.as_slice(),
                extra_header: record.extra_header.as_slice(),
                payload,
                datime: record.datime,
            },
            path,
        )?;
    }

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: streamer_info_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: u32::try_from(tree_streamer_info_payload.len()).unwrap_or(u32::MAX),
            key_len: streamer_info_key_len,
            seek_key: seek_info,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            extra_header: b"",
            payload: &tree_streamer_info_payload,
            datime,
        },
        path,
    )?;

    let mut keys_payload = Vec::with_capacity(usize::try_from(keys_payload_len).unwrap_or(0));
    keys_payload.extend_from_slice(
        &u32::try_from(objects.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    for (_, _, header) in &objects {
        keys_payload.extend_from_slice(header);
    }
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: keys_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: keys_payload_len,
            key_len: keys_key_len,
            seek_key: seek_keys,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &keys_payload,
            datime,
        },
        path,
    )?;

    let free_payload = free_payload(end);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: nbytes_free,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: seek_free,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

pub(in crate::writer) fn write_tree_and_objects_root_file(
    path: &Path,
    tree: &PendingTree,
    objects_pending: &[PendingObject],
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
    user_keyed_encoders: &[Rc<dyn RootKeyedObjectEncoder>],
) -> Result<()> {
    if tree.branches.is_empty() {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing trees without declared branches",
            },
            context: Box::new(tree_context(path, &tree.name)),
        });
    }

    let codecs = ObjectWriteCodecs {
        user_streamers,
        user_encoders,
        user_keyed_encoders,
    };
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
    let nbytes_name = 36_u32.saturating_add(u32::from(name_len).saturating_mul(2));

    let mut next_offset = u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes));
    let mut branch_baskets = Vec::with_capacity(tree.branches.len());
    let basket_context = BranchBasketContext {
        path,
        tree_name: &tree.name,
        user_streamers: codecs.user_streamers,
        user_encoders: codecs.user_encoders,
    };
    for branch in &tree.branches {
        let basket = if tree.entry_count == 0 {
            BranchBasket::empty()
        } else {
            BranchBasket::new(
                branch,
                &basket_context,
                tree.entry_count,
                next_offset,
                u64::from(DEFAULT_FILE_BEGIN),
            )?
        };
        next_offset = next_offset.saturating_add(u64::from(basket.nbytes));
        branch_baskets.push(basket);
    }

    let tree_key_len = key_header_len(
        SMALL_KEY_VERSION,
        "TTree",
        tree.name.as_bytes(),
        tree.title.as_bytes(),
        b"",
    );
    let tree_payload =
        serialize_tree_payload(tree, &branch_baskets, tree_key_len, codecs.user_streamers)?;
    let tree_record = KeyRecord {
        nbytes: key_record_nbytes(
            SMALL_KEY_VERSION,
            "TTree",
            tree.name.as_bytes(),
            tree.title.as_bytes(),
            b"",
            &tree_payload,
        ),
        version: SMALL_KEY_VERSION,
        objlen: u32::try_from(tree_payload.len()).unwrap_or(u32::MAX),
        key_len: tree_key_len,
        seek_key: next_offset,
        seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
        class_name: "TTree",
        name: tree.name.as_bytes(),
        title: tree.title.as_bytes(),
        extra_header: b"",
        payload: &tree_payload,
        datime,
    };
    let tree_header = serialize_key_header(&tree_record);
    next_offset = next_offset.saturating_add(u64::from(tree_record.nbytes));

    let objects = build_object_records(
        objects_pending,
        next_offset,
        u64::from(DEFAULT_FILE_BEGIN),
        datime,
        &codecs,
    )?;
    let seek_info = objects
        .last()
        .map(|(record, _, _)| record.seek_key.saturating_add(u64::from(record.nbytes)))
        .unwrap_or(next_offset);

    let mut dynamic_objects: Vec<_> = objects_pending
        .iter()
        .filter_map(|item| match &item.object {
            PendingWritableObject::Dynamic(object) => Some(object.clone()),
            PendingWritableObject::Collection(_) => None,
        })
        .collect();
    collect_tree_dynamic_objects(&mut dynamic_objects, tree);
    let streamer_payload =
        tree_and_dynamic_writer_streamer_info_payload(dynamic_objects.as_slice(), user_streamers)?;
    let streamer_info_key_len = key_header_len(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
    );
    let streamer_info_nbytes = key_record_nbytes(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
        &streamer_payload,
    );

    let keys_key_len = file_key_len;
    let object_headers_len = objects.iter().fold(0_u32, |total, (_, _, header)| {
        total.saturating_add(u32::try_from(header.len()).unwrap_or(u32::MAX))
    });
    let keys_payload_len = EMPTY_KEYS_PAYLOAD_LEN
        .saturating_add(u32::try_from(tree_header.len()).unwrap_or(u32::MAX))
        .saturating_add(object_headers_len);
    let keys_nbytes = u32::from(keys_key_len).saturating_add(keys_payload_len);
    let seek_keys = seek_info.saturating_add(u64::from(streamer_info_nbytes));

    let free_key_len = file_key_len;
    let nbytes_free = u32::from(free_key_len).saturating_add(EMPTY_FREE_PAYLOAD_LEN);
    let seek_free = seek_keys.saturating_add(u64::from(keys_nbytes));
    let end = seek_free.saturating_add(u64::from(nbytes_free));

    let uuid = make_uuid(path);
    let header = FileHeader::for_empty_file(
        end,
        seek_free,
        nbytes_free,
        1,
        nbytes_name,
        seek_info,
        streamer_info_nbytes,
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
            version: SMALL_KEY_VERSION,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: u64::from(DEFAULT_FILE_BEGIN),
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    for basket in &branch_baskets {
        if tree.entry_count == 0 {
            continue;
        }
        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: basket.nbytes,
                version: LARGE_KEY_VERSION,
                objlen: u32::try_from(basket.payload.len()).unwrap_or(u32::MAX),
                key_len: basket.key_len,
                seek_key: basket.seek_key,
                seek_pdir: basket.seek_pdir,
                class_name: "TBasket",
                name: basket.name.as_bytes(),
                title: tree.name.as_bytes(),
                extra_header: &basket.header,
                payload: &basket.payload,
                datime,
            },
            path,
        )?;
    }

    write_key_record(&mut file, tree_record, path)?;

    for (record, payload, _) in &objects {
        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: record.nbytes,
                version: record.version,
                objlen: record.objlen,
                key_len: record.key_len,
                seek_key: record.seek_key,
                seek_pdir: record.seek_pdir,
                class_name: record.class_name.as_str(),
                name: record.name.as_slice(),
                title: record.title.as_slice(),
                extra_header: record.extra_header.as_slice(),
                payload,
                datime: record.datime,
            },
            path,
        )?;
    }

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: streamer_info_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: u32::try_from(streamer_payload.len()).unwrap_or(u32::MAX),
            key_len: streamer_info_key_len,
            seek_key: seek_info,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            extra_header: b"",
            payload: &streamer_payload,
            datime,
        },
        path,
    )?;

    let mut keys_payload = Vec::with_capacity(usize::try_from(keys_payload_len).unwrap_or(0));
    keys_payload.extend_from_slice(
        &u32::try_from(1 + objects.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    keys_payload.extend_from_slice(&tree_header);
    for (_, _, header) in &objects {
        keys_payload.extend_from_slice(header);
    }
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: keys_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: keys_payload_len,
            key_len: keys_key_len,
            seek_key: seek_keys,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &keys_payload,
            datime,
        },
        path,
    )?;

    let free_payload = free_payload(end);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: nbytes_free,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: seek_free,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

pub(in crate::writer) fn write_root_file_with_directories(
    path: &Path,
    content: &PendingContent,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
    user_keyed_encoders: &[Rc<dyn RootKeyedObjectEncoder>],
) -> Result<()> {
    if let Some(tree) = content.tree.as_ref()
        && tree.branches.is_empty()
    {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing trees without declared branches",
            },
            context: Box::new(tree_context(path, &tree.name)),
        });
    }

    for object in &content.objects {
        if object.key_name.is_empty() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing top-level objects without a key name",
                },
                context: Box::new(file_context(path)),
            });
        }
    }

    for directory in &content.directories {
        validate_directory_content(path, directory)?;
    }

    let codecs = ObjectWriteCodecs {
        user_streamers,
        user_encoders,
        user_keyed_encoders,
    };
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
    let nbytes_name = 36_u32.saturating_add(u32::from(name_len).saturating_mul(2));

    let root_tree = if let Some(tree) = content.tree.as_ref() {
        build_tree_records(
            tree,
            path,
            u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes)),
            u64::from(DEFAULT_FILE_BEGIN),
            datime,
            &codecs,
        )?
    } else {
        None
    };
    let root_objects_start = root_tree
        .as_ref()
        .map(|tree| {
            tree.record
                .seek_key
                .saturating_add(u64::from(tree.record.nbytes))
        })
        .unwrap_or_else(|| u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes)));
    let root_objects = build_object_records(
        &content.objects,
        root_objects_start,
        u64::from(DEFAULT_FILE_BEGIN),
        datime,
        &codecs,
    )?;

    let mut next_offset = root_objects
        .last()
        .map(|(record, _, _)| record.seek_key.saturating_add(u64::from(record.nbytes)))
        .or_else(|| {
            root_tree.as_ref().map(|tree| {
                tree.record
                    .seek_key
                    .saturating_add(u64::from(tree.record.nbytes))
            })
        })
        .unwrap_or_else(|| u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes)));

    let mut directories = Vec::with_capacity(content.directories.len());
    for directory in &content.directories {
        let records = build_directory_records(
            path,
            directory,
            next_offset,
            u64::from(DEFAULT_FILE_BEGIN),
            datime,
            &codecs,
        )?;
        next_offset = records
            .keys_record
            .seek_key
            .saturating_add(u64::from(records.keys_record.nbytes));
        directories.push(records);
    }

    let mut dynamic_objects: Vec<DynamicObject> = content
        .objects
        .iter()
        .filter_map(|item| match &item.object {
            PendingWritableObject::Dynamic(object) => Some(object.clone()),
            PendingWritableObject::Collection(_) => None,
        })
        .collect();
    if let Some(tree) = &content.tree {
        collect_tree_dynamic_objects(&mut dynamic_objects, tree);
    }
    for directory in &content.directories {
        collect_directory_dynamic_objects(&mut dynamic_objects, directory);
    }
    let has_tree = content.tree.is_some() || content.directories.iter().any(directory_has_tree);
    let streamer_payload = if has_tree {
        tree_and_dynamic_writer_streamer_info_payload(dynamic_objects.as_slice(), user_streamers)?
    } else {
        dynamic_writer_streamer_info_payload(dynamic_objects.as_slice(), user_streamers)?
    };
    let streamer_info_key_len = key_header_len(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
    );
    let streamer_info_nbytes = key_record_nbytes(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
        &streamer_payload,
    );
    let seek_info = next_offset;

    let root_headers_len = root_tree
        .as_ref()
        .map(|tree| u32::try_from(tree.header.len()).unwrap_or(u32::MAX))
        .unwrap_or(0)
        .saturating_add(root_objects.iter().fold(0_u32, |total, (_, _, header)| {
            total.saturating_add(u32::try_from(header.len()).unwrap_or(u32::MAX))
        }))
        .saturating_add(directories.iter().fold(0_u32, |total, directory| {
            total
                .saturating_add(u32::try_from(directory.directory_header.len()).unwrap_or(u32::MAX))
        }));
    let keys_payload_len = EMPTY_KEYS_PAYLOAD_LEN.saturating_add(root_headers_len);
    let keys_nbytes = u32::from(file_key_len).saturating_add(keys_payload_len);
    let seek_keys = seek_info.saturating_add(u64::from(streamer_info_nbytes));

    let free_key_len = file_key_len;
    let nbytes_free = u32::from(free_key_len).saturating_add(EMPTY_FREE_PAYLOAD_LEN);
    let seek_free = seek_keys.saturating_add(u64::from(keys_nbytes));
    let end = seek_free.saturating_add(u64::from(nbytes_free));

    let uuid = make_uuid(path);
    let header = FileHeader::for_empty_file(
        end,
        seek_free,
        nbytes_free,
        1,
        nbytes_name,
        seek_info,
        streamer_info_nbytes,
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
            version: SMALL_KEY_VERSION,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: u64::from(DEFAULT_FILE_BEGIN),
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    if let Some(tree) = &root_tree {
        for basket in &tree.baskets {
            if basket.nbytes == 0 {
                continue;
            }
            write_key_record(
                &mut file,
                KeyRecord {
                    nbytes: basket.nbytes,
                    version: LARGE_KEY_VERSION,
                    objlen: u32::try_from(basket.payload.len()).unwrap_or(u32::MAX),
                    key_len: basket.key_len,
                    seek_key: basket.seek_key,
                    seek_pdir: basket.seek_pdir,
                    class_name: "TBasket",
                    name: basket.name.as_bytes(),
                    title: tree.record.name.as_slice(),
                    extra_header: &basket.header,
                    payload: &basket.payload,
                    datime,
                },
                path,
            )?;
        }
        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: tree.record.nbytes,
                version: tree.record.version,
                objlen: tree.record.objlen,
                key_len: tree.record.key_len,
                seek_key: tree.record.seek_key,
                seek_pdir: tree.record.seek_pdir,
                class_name: tree.record.class_name.as_str(),
                name: tree.record.name.as_slice(),
                title: tree.record.title.as_slice(),
                extra_header: tree.record.extra_header.as_slice(),
                payload: &tree.payload,
                datime: tree.record.datime,
            },
            path,
        )?;
    }

    for (record, payload, _) in &root_objects {
        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: record.nbytes,
                version: record.version,
                objlen: record.objlen,
                key_len: record.key_len,
                seek_key: record.seek_key,
                seek_pdir: record.seek_pdir,
                class_name: record.class_name.as_str(),
                name: record.name.as_slice(),
                title: record.title.as_slice(),
                extra_header: record.extra_header.as_slice(),
                payload,
                datime: record.datime,
            },
            path,
        )?;
    }

    for directory in &directories {
        write_directory_records_recursive(&mut file, directory, path, datime)?;
    }

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: streamer_info_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: u32::try_from(streamer_payload.len()).unwrap_or(u32::MAX),
            key_len: streamer_info_key_len,
            seek_key: seek_info,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            extra_header: b"",
            payload: &streamer_payload,
            datime,
        },
        path,
    )?;

    let mut root_keys_payload = Vec::with_capacity(usize::try_from(keys_payload_len).unwrap_or(0));
    root_keys_payload.extend_from_slice(
        &u32::try_from(usize::from(root_tree.is_some()) + root_objects.len() + directories.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    if let Some(tree) = &root_tree {
        root_keys_payload.extend_from_slice(&tree.header);
    }
    for (_, _, header) in &root_objects {
        root_keys_payload.extend_from_slice(header);
    }
    for directory in &directories {
        root_keys_payload.extend_from_slice(&directory.directory_header);
    }
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: keys_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: keys_payload_len,
            key_len: file_key_len,
            seek_key: seek_keys,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &root_keys_payload,
            datime,
        },
        path,
    )?;

    let free_payload = free_payload(end);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: nbytes_free,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: seek_free,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

fn validate_directory_content(path: &Path, directory: &PendingDirectory) -> Result<()> {
    if let Some(tree) = directory.content.tree.as_ref()
        && tree.branches.is_empty()
    {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing trees without declared branches",
            },
            context: Box::new(tree_context(path, &tree.name)),
        });
    }

    for object in &directory.content.objects {
        if object.key_name.is_empty() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing directory objects without a key name",
                },
                context: Box::new(file_context(path)),
            });
        }
    }

    for child in &directory.content.directories {
        validate_directory_content(path, child)?;
    }

    Ok(())
}

fn collect_directory_dynamic_objects(
    buffer: &mut Vec<DynamicObject>,
    directory: &PendingDirectory,
) {
    if let Some(tree) = &directory.content.tree {
        collect_tree_dynamic_objects(buffer, tree);
    }
    buffer.extend(
        directory
            .content
            .objects
            .iter()
            .filter_map(|item| match &item.object {
                PendingWritableObject::Dynamic(object) => Some(object.clone()),
                PendingWritableObject::Collection(_) => None,
            }),
    );
    for child in &directory.content.directories {
        collect_directory_dynamic_objects(buffer, child);
    }
}

pub(super) fn collect_tree_dynamic_objects(buffer: &mut Vec<DynamicObject>, tree: &PendingTree) {
    for branch in &tree.branches {
        if let PendingBranchStorage::Object(object_branch) = &branch.storage {
            buffer.push(object_branch.prototype.clone());
            buffer.extend(object_branch.entries.iter().cloned());
        } else if let PendingBranchStorage::JaggedPrimitive(_) = &branch.storage {
            continue;
        } else if let PendingBranchStorage::String(_) = &branch.storage {
            continue;
        } else if let PendingBranchStorage::Clones(clones_branch) = &branch.storage {
            buffer.push(clones_branch.prototype.clone());
            for entry in &clones_branch.entries {
                buffer.extend(entry.iter().cloned());
            }
        }
    }
}

fn directory_has_tree(directory: &PendingDirectory) -> bool {
    directory.content.tree.is_some() || directory.content.directories.iter().any(directory_has_tree)
}

fn write_directory_records_recursive(
    file: &mut impl Write,
    directory: &BuiltDirectoryRecords,
    path: &Path,
    datime: u32,
) -> Result<()> {
    write_key_record(
        file,
        KeyRecord {
            nbytes: directory.directory_record.nbytes,
            version: directory.directory_record.version,
            objlen: directory.directory_record.objlen,
            key_len: directory.directory_record.key_len,
            seek_key: directory.directory_record.seek_key,
            seek_pdir: directory.directory_record.seek_pdir,
            class_name: directory.directory_record.class_name.as_str(),
            name: directory.directory_record.name.as_slice(),
            title: directory.directory_record.title.as_slice(),
            extra_header: directory.directory_record.extra_header.as_slice(),
            payload: &directory.directory_payload,
            datime: directory.directory_record.datime,
        },
        path,
    )?;

    if let Some(tree) = &directory.tree {
        for basket in &tree.baskets {
            if basket.nbytes == 0 {
                continue;
            }
            write_key_record(
                file,
                KeyRecord {
                    nbytes: basket.nbytes,
                    version: LARGE_KEY_VERSION,
                    objlen: u32::try_from(basket.payload.len()).unwrap_or(u32::MAX),
                    key_len: basket.key_len,
                    seek_key: basket.seek_key,
                    seek_pdir: basket.seek_pdir,
                    class_name: "TBasket",
                    name: basket.name.as_bytes(),
                    title: tree.record.name.as_slice(),
                    extra_header: &basket.header,
                    payload: &basket.payload,
                    datime,
                },
                path,
            )?;
        }

        write_key_record(
            file,
            KeyRecord {
                nbytes: tree.record.nbytes,
                version: tree.record.version,
                objlen: tree.record.objlen,
                key_len: tree.record.key_len,
                seek_key: tree.record.seek_key,
                seek_pdir: tree.record.seek_pdir,
                class_name: tree.record.class_name.as_str(),
                name: tree.record.name.as_slice(),
                title: tree.record.title.as_slice(),
                extra_header: tree.record.extra_header.as_slice(),
                payload: &tree.payload,
                datime: tree.record.datime,
            },
            path,
        )?;
    }

    for (record, payload, _) in &directory.objects {
        write_key_record(
            file,
            KeyRecord {
                nbytes: record.nbytes,
                version: record.version,
                objlen: record.objlen,
                key_len: record.key_len,
                seek_key: record.seek_key,
                seek_pdir: record.seek_pdir,
                class_name: record.class_name.as_str(),
                name: record.name.as_slice(),
                title: record.title.as_slice(),
                extra_header: record.extra_header.as_slice(),
                payload,
                datime: record.datime,
            },
            path,
        )?;
    }

    for child in &directory.directories {
        write_directory_records_recursive(file, child, path, datime)?;
    }

    write_key_record(
        file,
        KeyRecord {
            nbytes: directory.keys_record.nbytes,
            version: directory.keys_record.version,
            objlen: directory.keys_record.objlen,
            key_len: directory.keys_record.key_len,
            seek_key: directory.keys_record.seek_key,
            seek_pdir: directory.keys_record.seek_pdir,
            class_name: directory.keys_record.class_name.as_str(),
            name: directory.keys_record.name.as_slice(),
            title: directory.keys_record.title.as_slice(),
            extra_header: directory.keys_record.extra_header.as_slice(),
            payload: &directory.keys_payload,
            datime: directory.keys_record.datime,
        },
        path,
    )
}
