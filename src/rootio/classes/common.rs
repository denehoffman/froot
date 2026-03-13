use crate::Result;
use crate::rootio::RootObjectCodec;
use crate::rootio::read::{ReadBuffer, ReadContext};
use crate::rootio::streamer::StreamerDesc;
use crate::rootio::write::{WriteBuffer, WriteContext};

const ROOT_TIO_FEATURES_CHECKSUM: u32 = 0x1aa1_2f10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TObjectV1 {
    pub(crate) bits: u32,
}

impl TObjectV1 {
    pub(crate) fn new(bits: u32) -> Self {
        Self { bits }
    }
}

impl RootObjectCodec for TObjectV1 {
    const CLASS_NAME: &'static str = "TObject";
    const VERSION: i16 = 1;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.write_u16(Self::VERSION as u16);
        buffer.write_u32(0);
        buffer.write_u32(self.bits);
    }

    fn decode_from(buffer: &mut ReadBuffer<'_>, _context: &mut ReadContext) -> Result<Self> {
        let _version = buffer.read_u16()?;
        let _unique_id = buffer.read_u32()?;
        let bits = buffer.read_u32()?;
        Ok(Self { bits })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TNamedV1 {
    pub(crate) bits: u32,
    pub(crate) name: String,
    pub(crate) title: String,
}

impl TNamedV1 {
    pub(crate) fn new(name: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            bits: 0,
            name: name.into(),
            title: title.into(),
        }
    }

    pub(crate) fn with_bits(mut self, bits: u32) -> Self {
        self.bits = bits;
        self
    }
}

impl RootObjectCodec for TNamedV1 {
    const CLASS_NAME: &'static str = "TNamed";
    const VERSION: i16 = 1;

    fn encode_into(&self, buffer: &mut WriteBuffer, context: &mut WriteContext) {
        TObjectV1::new(self.bits).encode_into(buffer, context);
        buffer.write_tstring(self.name.as_bytes());
        buffer.write_tstring(self.title.as_bytes());
    }

    fn decode_from(buffer: &mut ReadBuffer<'_>, context: &mut ReadContext) -> Result<Self> {
        let object = TObjectV1::decode_from(buffer, context)?;
        let name = buffer.read_tstring()?;
        let title = buffer.read_tstring()?;
        Ok(Self {
            bits: object.bits,
            name,
            title,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TAttLineV2 {
    pub(crate) color: i16,
    pub(crate) style: i16,
    pub(crate) width: i16,
}

impl Default for TAttLineV2 {
    fn default() -> Self {
        Self {
            color: 602,
            style: 1,
            width: 1,
        }
    }
}

impl RootObjectCodec for TAttLineV2 {
    const CLASS_NAME: &'static str = "TAttLine";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.write_i16(self.color);
        buffer.write_i16(self.style);
        buffer.write_i16(self.width);
    }

    fn decode_from(buffer: &mut ReadBuffer<'_>, _context: &mut ReadContext) -> Result<Self> {
        Ok(Self {
            color: buffer.read_i16()?,
            style: buffer.read_i16()?,
            width: buffer.read_i16()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TAttFillV2 {
    pub(crate) color: i16,
    pub(crate) style: i16,
}

impl Default for TAttFillV2 {
    fn default() -> Self {
        Self {
            color: 0,
            style: 1001,
        }
    }
}

impl RootObjectCodec for TAttFillV2 {
    const CLASS_NAME: &'static str = "TAttFill";
    const VERSION: i16 = 2;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.write_i16(self.color);
        buffer.write_i16(self.style);
    }

    fn decode_from(buffer: &mut ReadBuffer<'_>, _context: &mut ReadContext) -> Result<Self> {
        Ok(Self {
            color: buffer.read_i16()?,
            style: buffer.read_i16()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TAttMarkerV3 {
    pub(crate) color: i16,
    pub(crate) style: i16,
    pub(crate) size: f32,
}

impl Default for TAttMarkerV3 {
    fn default() -> Self {
        Self {
            color: 1,
            style: 1,
            size: 1.0,
        }
    }
}

impl RootObjectCodec for TAttMarkerV3 {
    const CLASS_NAME: &'static str = "TAttMarker";
    const VERSION: i16 = 3;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.write_i16(self.color);
        buffer.write_i16(self.style);
        buffer.write_f32(self.size);
    }

    fn decode_from(buffer: &mut ReadBuffer<'_>, _context: &mut ReadContext) -> Result<Self> {
        Ok(Self {
            color: buffer.read_i16()?,
            style: buffer.read_i16()?,
            size: buffer.read_f32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct TioFeaturesV0 {
    pub(crate) bits: u8,
}

impl RootObjectCodec for TioFeaturesV0 {
    const CLASS_NAME: &'static str = "ROOT::TIOFeatures";
    const VERSION: i16 = 0;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        buffer.write_u32(ROOT_TIO_FEATURES_CHECKSUM);
        buffer.push_u8(self.bits);
    }

    fn decode_from(buffer: &mut ReadBuffer<'_>, _context: &mut ReadContext) -> Result<Self> {
        let _checksum = buffer.read_u32()?;
        let bits = buffer.read_u8()?;
        Ok(Self { bits })
    }

    fn streamer() -> Option<StreamerDesc> {
        Some(StreamerDesc {
            class_name: Self::CLASS_NAME,
            version: 7,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TObjArrayV3 {
    pub(crate) bits: u32,
    pub(crate) name: String,
    pub(crate) lower_bound: i32,
    pub(crate) objects: Vec<Vec<u8>>,
}

impl TObjArrayV3 {
    pub(crate) fn new(objects: Vec<Vec<u8>>) -> Self {
        Self {
            bits: 0,
            name: String::new(),
            lower_bound: 0,
            objects,
        }
    }
}

impl RootObjectCodec for TObjArrayV3 {
    const CLASS_NAME: &'static str = "TObjArray";
    const VERSION: i16 = 3;

    fn encode_into(&self, buffer: &mut WriteBuffer, context: &mut WriteContext) {
        TObjectV1::new(self.bits).encode_into(buffer, context);
        buffer.write_tstring(self.name.as_bytes());
        buffer.write_i32(i32::try_from(self.objects.len()).unwrap_or(i32::MAX));
        buffer.write_i32(self.lower_bound);
        for object in &self.objects {
            buffer.extend_from_slice(object);
        }
    }

    fn decode_from(buffer: &mut ReadBuffer<'_>, context: &mut ReadContext) -> Result<Self> {
        let object = TObjectV1::decode_from(buffer, context)?;
        let name = buffer.read_tstring()?;
        let nobjects = usize::try_from(buffer.read_i32()?).unwrap_or(0);
        let lower_bound = buffer.read_i32()?;
        let objects = Vec::with_capacity(nobjects);
        Ok(Self {
            bits: object.bits,
            name,
            lower_bound,
            objects,
        })
    }
}
