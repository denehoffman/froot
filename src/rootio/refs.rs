pub(crate) const BYTE_COUNT_MASK: u32 = 0x4000_0000;
pub(crate) const CLASS_MASK: u32 = 0x8000_0000;
pub(crate) const NEW_CLASS_TAG: u32 = 0xffff_ffff;
pub(crate) const MAP_OFFSET: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WriteClassRef {
    tag: u32,
}

impl WriteClassRef {
    pub(crate) fn new(wrapper_offset: u32) -> Self {
        Self {
            tag: wrapper_offset.saturating_add(4).saturating_add(MAP_OFFSET),
        }
    }

    pub(crate) fn object_any_tag(self) -> u32 {
        CLASS_MASK | self.tag
    }
}
