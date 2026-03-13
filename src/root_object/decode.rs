use crate::root_object::CollectionObject;
use crate::{Error, Result};

#[derive(Clone, Copy, Debug)]
pub(crate) struct CollectionFrame {
    pub(crate) end: usize,
    pub(crate) version: i16,
    pub(crate) start_offset: u64,
}

pub(crate) trait CollectionDecodeBackend {
    fn read_collection_frame(
        &mut self,
        section: &'static str,
        class_name: &'static str,
    ) -> Result<CollectionFrame>;
    fn finish_collection_frame(&mut self, frame: CollectionFrame, what: &'static str)
    -> Result<()>;
    fn read_tobject_header(&mut self, section: &'static str) -> Result<()>;
    fn read_tstring(&mut self, section: &'static str) -> Result<String>;
    fn read_len_i32(&mut self, field: &'static str, section: &'static str) -> Result<usize>;
    fn read_i32(&mut self, section: &'static str) -> Result<i32>;
    fn read_u8(&mut self, section: &'static str) -> Result<u8>;
    fn skip(&mut self, len: usize, section: &'static str) -> Result<()>;
    fn read_collection_object_any(
        &mut self,
        section: &'static str,
        what: &'static str,
        offset: u64,
    ) -> Result<Option<CollectionObject>>;
    fn unsupported_root_class(&self, class_name: &str) -> Error;
    fn unsupported_root_class_version(
        &self,
        class_name: &'static str,
        version: i16,
        offset: u64,
    ) -> Error;
    fn unsupported_feature(&self, name: &'static str, offset: u64) -> Error;
}

pub(crate) fn read_collection_object_by_class<B: CollectionDecodeBackend>(
    backend: &mut B,
    class_name: &str,
    section: &'static str,
) -> Result<CollectionObject> {
    match class_name {
        "TObjString" => read_tobj_string(backend, section),
        "TObjArray" => read_tobj_array(backend, section),
        "TList" => read_tlist(backend, section),
        "TMap" => read_tmap(backend, section),
        other => Err(backend.unsupported_root_class(other)),
    }
}

fn read_tobj_string<B: CollectionDecodeBackend>(
    backend: &mut B,
    section: &'static str,
) -> Result<CollectionObject> {
    let frame = backend.read_collection_frame(section, "TObjString")?;
    if frame.version < 1 {
        return Err(backend.unsupported_root_class_version(
            "TObjString",
            frame.version,
            frame.start_offset,
        ));
    }
    backend.read_tobject_header(section)?;
    let string = backend.read_tstring(section)?;
    backend.finish_collection_frame(frame, "TObjString payload")?;
    Ok(CollectionObject::obj_string(string))
}

fn read_tobj_array<B: CollectionDecodeBackend>(
    backend: &mut B,
    section: &'static str,
) -> Result<CollectionObject> {
    let frame = backend.read_collection_frame(section, "TObjArray")?;
    expect_version(backend, "TObjArray", frame, 3)?;
    backend.read_tobject_header(section)?;
    let name = backend.read_tstring(section)?;
    let nobjects = backend.read_len_i32("TObjArray::nobjects", section)?;
    let _lower_bound = backend.read_i32(section)?;
    let mut items = Vec::with_capacity(nobjects);
    for _ in 0..nobjects {
        items.push(backend.read_collection_object_any(
            section,
            "TObjArray entry",
            frame.start_offset,
        )?);
    }
    backend.finish_collection_frame(frame, "TObjArray payload")?;
    Ok(CollectionObject::obj_array(name, items))
}

fn read_tlist<B: CollectionDecodeBackend>(
    backend: &mut B,
    section: &'static str,
) -> Result<CollectionObject> {
    let frame = backend.read_collection_frame(section, "TList")?;
    expect_version(backend, "TList", frame, 5)?;
    backend.read_tobject_header(section)?;
    let name = backend.read_tstring(section)?;
    let nobjects = backend.read_len_i32("TList::nobjects", section)?;
    let mut items = Vec::with_capacity(nobjects);
    for _ in 0..nobjects {
        if let Some(object) =
            backend.read_collection_object_any(section, "TList entry", frame.start_offset)?
        {
            items.push(object);
        }
        let nch = backend.read_u8(section)?;
        let option_len = if nch == u8::MAX {
            backend.read_len_i32("TList option length", section)?
        } else {
            usize::from(nch)
        };
        backend.skip(option_len, section)?;
    }
    backend.finish_collection_frame(frame, "TList payload")?;
    Ok(CollectionObject::list(name, items))
}

fn read_tmap<B: CollectionDecodeBackend>(
    backend: &mut B,
    section: &'static str,
) -> Result<CollectionObject> {
    let frame = backend.read_collection_frame(section, "TMap")?;
    if !(1..=3).contains(&frame.version) {
        return Err(backend.unsupported_root_class_version(
            "TMap",
            frame.version,
            frame.start_offset,
        ));
    }

    let mut name = String::from("TMap");
    if frame.version > 2 {
        backend.read_tobject_header(section)?;
    }
    if frame.version > 1 {
        name = backend.read_tstring(section)?;
    }

    let nobjects = backend.read_len_i32("TMap::fNobjects", section)?;
    let mut entries = Vec::with_capacity(nobjects);
    for _ in 0..nobjects {
        let key = backend
            .read_collection_object_any(section, "TMap key", frame.start_offset)?
            .ok_or_else(|| backend.unsupported_feature("null TMap key", frame.start_offset))?;
        let value = backend
            .read_collection_object_any(section, "TMap value", frame.start_offset)?
            .ok_or_else(|| backend.unsupported_feature("null TMap value", frame.start_offset))?;
        entries.push((key, value));
    }

    backend.finish_collection_frame(frame, "TMap payload")?;
    Ok(CollectionObject::map(name, entries))
}

fn expect_version<B: CollectionDecodeBackend>(
    backend: &B,
    class_name: &'static str,
    frame: CollectionFrame,
    expected: i16,
) -> Result<()> {
    if frame.version != expected {
        return Err(backend.unsupported_root_class_version(
            class_name,
            frame.version,
            frame.start_offset,
        ));
    }
    Ok(())
}
