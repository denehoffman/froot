#[derive(Clone, Debug)]
pub(in crate::raw::tree) struct BranchRecord {
    pub(in crate::raw::tree) name: String,
    pub(in crate::raw::tree) title: String,
    pub(in crate::raw::tree) class_name: String,
    pub(in crate::raw::tree) object_class_name: Option<String>,
    pub(in crate::raw::tree) object_class_version: Option<i32>,
    pub(in crate::raw::tree) leaf: Option<LeafRecord>,
    pub(in crate::raw::tree) split_children: Vec<BranchRecord>,
    pub(in crate::raw::tree) uses_offset_layout: bool,
    pub(in crate::raw::tree) entry_count: u64,
    pub(in crate::raw::tree) baskets: Vec<crate::tree::BasketMetadata>,
}

#[derive(Clone, Debug)]
pub(in crate::raw::tree) struct LeafBase {
    pub(in crate::raw::tree) name: String,
    pub(in crate::raw::tree) len: usize,
    pub(in crate::raw::tree) is_unsigned: bool,
    pub(in crate::raw::tree) counter_name: Option<String>,
}

#[derive(Clone, Debug)]
pub(in crate::raw::tree) struct LeafRecord {
    pub(in crate::raw::tree) name: String,
    pub(in crate::raw::tree) kind: LeafKind,
    pub(in crate::raw::tree) len: usize,
    pub(in crate::raw::tree) counter_name: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::raw::tree) enum LeafKind {
    Primitive(crate::tree::PrimitiveKind),
    String(crate::tree::StringKind),
    Object,
}

#[derive(Clone, Debug)]
pub(in crate::raw::tree) struct NamedFields {
    pub(in crate::raw::tree) name: String,
    pub(in crate::raw::tree) title: String,
}
