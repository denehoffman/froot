use crate::raw::key::RawKey;

/// Cheap metadata handle for an object stored in a ROOT file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    path: String,
    name: String,
    title: String,
    class_name: String,
    cycle: u16,
    compressed_bytes: u32,
    uncompressed_bytes: u32,
    key_len: u16,
    seek_key: u64,
}

impl Key {
    /// Returns the canonical object path for this key within its directory.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the local object name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the object title stored in the key metadata.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the ROOT class name declared by the key.
    #[must_use]
    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    /// Returns the ROOT key cycle.
    #[must_use]
    pub fn cycle(&self) -> u16 {
        self.cycle
    }

    /// Returns the total on-disk size of the record, including key metadata.
    #[must_use]
    pub fn compressed_bytes(&self) -> u32 {
        self.compressed_bytes
    }

    /// Returns the uncompressed object payload size declared by the key.
    #[must_use]
    pub fn uncompressed_bytes(&self) -> u32 {
        self.uncompressed_bytes
    }

    /// Returns the number of bytes occupied by the key metadata itself.
    #[must_use]
    pub fn key_len(&self) -> u16 {
        self.key_len
    }

    /// Returns the byte offset at which the full record begins in the file.
    #[must_use]
    pub fn seek_key(&self) -> u64 {
        self.seek_key
    }
}

impl From<RawKey> for Key {
    fn from(raw: RawKey) -> Self {
        Self {
            path: raw.name().to_owned(),
            name: raw.name().to_owned(),
            title: raw.title().to_owned(),
            class_name: raw.class_name().to_owned(),
            cycle: raw.cycle(),
            compressed_bytes: raw.nbytes(),
            uncompressed_bytes: raw.objlen(),
            key_len: raw.key_len(),
            seek_key: raw.seek_key(),
        }
    }
}
