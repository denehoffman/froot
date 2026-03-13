#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct StreamerDesc {
    pub(crate) class_name: &'static str,
    pub(crate) version: i16,
}

pub(crate) fn tree_writer_streamer_info_payload() -> &'static [u8] {
    include_bytes!("../data/tree_streamer_info.bin")
}
