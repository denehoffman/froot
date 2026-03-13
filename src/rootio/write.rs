use crate::rootio::refs::{BYTE_COUNT_MASK, NEW_CLASS_TAG};

#[derive(Default)]
pub(crate) struct WriteContext;

#[derive(Clone, Debug, Default)]
pub(crate) struct WriteBuffer {
    bytes: Vec<u8>,
}

impl WriteBuffer {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(capacity),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.bytes.len()
    }

    pub(crate) fn push_u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub(crate) fn extend_from_slice(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    pub(crate) fn write_u16(&mut self, value: u16) {
        write_u16(&mut self.bytes, value);
    }

    pub(crate) fn write_u32(&mut self, value: u32) {
        write_u32(&mut self.bytes, value);
    }

    pub(crate) fn write_i16(&mut self, value: i16) {
        write_i16(&mut self.bytes, value);
    }

    pub(crate) fn write_i32(&mut self, value: i32) {
        write_i32(&mut self.bytes, value);
    }

    pub(crate) fn write_i64(&mut self, value: i64) {
        write_i64(&mut self.bytes, value);
    }

    pub(crate) fn write_f32(&mut self, value: f32) {
        write_f32(&mut self.bytes, value);
    }

    pub(crate) fn write_f64(&mut self, value: f64) {
        write_f64(&mut self.bytes, value);
    }

    pub(crate) fn write_tstring(&mut self, bytes: &[u8]) {
        append_tstring(&mut self.bytes, bytes);
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

pub(crate) fn frame_bytes(version: i16, body: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(body.len().saturating_add(6));
    let frame_len = 2usize.saturating_add(body.len());
    write_u32(
        &mut bytes,
        BYTE_COUNT_MASK | u32::try_from(frame_len).unwrap_or(u32::MAX),
    );
    write_i16(&mut bytes, version);
    bytes.extend_from_slice(body);
    bytes
}

pub(crate) fn wrap_object_any_new_class(class_name: &str, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let wrapper_len = 4usize
        .saturating_add(class_name.len().saturating_add(1))
        .saturating_add(payload.len());
    write_u32(
        &mut bytes,
        BYTE_COUNT_MASK | u32::try_from(wrapper_len).unwrap_or(u32::MAX),
    );
    write_u32(&mut bytes, NEW_CLASS_TAG);
    bytes.extend_from_slice(class_name.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(payload);
    bytes
}

pub(crate) fn wrap_object_any_existing_class(tag: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let wrapper_len = 4usize.saturating_add(payload.len());
    write_u32(
        &mut bytes,
        BYTE_COUNT_MASK | u32::try_from(wrapper_len).unwrap_or(u32::MAX),
    );
    write_u32(&mut bytes, tag);
    bytes.extend_from_slice(payload);
    bytes
}

pub(crate) fn append_tstring(buffer: &mut Vec<u8>, bytes: &[u8]) {
    match u8::try_from(bytes.len()) {
        Ok(len) if len < u8::MAX => buffer.push(len),
        _ => {
            buffer.push(u8::MAX);
            buffer.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
        }
    }
    buffer.extend_from_slice(bytes);
}

pub(crate) fn tstring_size(value: &str) -> u16 {
    tstring_size_bytes(value.len())
}

pub(crate) fn tstring_size_bytes(len: usize) -> u16 {
    let prefix = if u8::try_from(len).is_ok_and(|value| value < u8::MAX) {
        1usize
    } else {
        5usize
    };
    u16::try_from(prefix.saturating_add(len)).unwrap_or(u16::MAX)
}

pub(crate) fn write_u16(buffer: &mut Vec<u8>, value: u16) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

pub(crate) fn write_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

pub(crate) fn write_u64(buffer: &mut Vec<u8>, value: u64) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

pub(crate) fn write_i16(buffer: &mut Vec<u8>, value: i16) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

pub(crate) fn write_i32(buffer: &mut Vec<u8>, value: i32) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

pub(crate) fn write_i64(buffer: &mut Vec<u8>, value: i64) {
    buffer.extend_from_slice(&value.to_be_bytes());
}

pub(crate) fn write_f32(buffer: &mut Vec<u8>, value: f32) {
    write_u32(buffer, value.to_bits());
}

pub(crate) fn write_f64(buffer: &mut Vec<u8>, value: f64) {
    write_u64(buffer, value.to_bits());
}
