use crate::rootio::classes::common::{
    TAttFillV2, TAttLineV2, TAttMarkerV3, TNamedV1, TObjArrayV3, TObjectV1, TioFeaturesV0,
};
use crate::rootio::refs::WriteClassRef;
use crate::rootio::write::{
    WriteBuffer, WriteContext, frame_bytes, wrap_object_any_existing_class,
    wrap_object_any_new_class,
};
use crate::rootio::{RootObjectCodec, encode_framed_object};
use crate::tree::PrimitiveKind;

pub(crate) const DEFAULT_TREE_BASKET_SIZE: i32 = 32_000;
pub(crate) const DEFAULT_TREE_TIMER_INTERVAL: i32 = 0;
pub(crate) const DEFAULT_TREE_SCAN_FIELD: i32 = 25;
pub(crate) const DEFAULT_TREE_ENTRY_OFFSET_LEN: i32 = 1_000;
pub(crate) const DEFAULT_TREE_ESTIMATE: i64 = 1_000_000;
pub(crate) const DEFAULT_TREE_AUTO_SAVE: i64 = -300_000_000;
pub(crate) const DEFAULT_TREE_AUTO_FLUSH: i64 = -30_000_000;
pub(crate) const DEFAULT_TREE_MAX_ENTRIES: i64 = 1_000_000_000_000;
pub(crate) const DEFAULT_TREE_MAX_ENTRY_LOOP: i64 = 1_000_000_000_000;
pub(crate) const DEFAULT_BRANCH_COMPRESS: i32 = 0;
pub(crate) const DEFAULT_BRANCH_MAX_BASKETS: usize = 10;

#[derive(Clone, Copy, Debug)]
pub(crate) struct PrimitiveBranchSpec<'a> {
    pub(crate) name: &'a str,
    pub(crate) title: &'a str,
    pub(crate) primitive: PrimitiveKind,
    pub(crate) len: usize,
    pub(crate) counter_name: Option<&'a str>,
    pub(crate) counter_branch_index: Option<usize>,
    pub(crate) counter_max: Option<usize>,
    pub(crate) leaf_max_i32: Option<i32>,
    pub(crate) leaf_max_u32: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ObjectBranchSpec<'a> {
    pub(crate) name: &'a str,
    pub(crate) title: &'a str,
    pub(crate) class_name: &'a str,
    pub(crate) class_version: i16,
    pub(crate) checksum: u32,
    pub(crate) branch_bits: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct BranchBasketInfo {
    pub(crate) nbytes: u32,
    pub(crate) seek_key: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TBasketHeaderV3 {
    pub(crate) entry_size: u32,
    pub(crate) entry_count: u64,
    pub(crate) key_len: u16,
    pub(crate) payload_len: usize,
    pub(crate) data_len: usize,
}

impl TBasketHeaderV3 {
    pub(crate) fn encode(self) -> Vec<u8> {
        let total_nbytes = u32::from(self.key_len)
            .saturating_add(u32::try_from(self.payload_len).unwrap_or(u32::MAX));
        let last = u32::from(self.key_len)
            .saturating_add(u32::try_from(self.data_len).unwrap_or(u32::MAX));
        let mut buffer = WriteBuffer::with_capacity(19);
        buffer.write_u16(3);
        buffer.write_u32(total_nbytes);
        buffer.write_u32(self.entry_size);
        buffer.write_u32(u32::try_from(self.entry_count).unwrap_or(u32::MAX));
        buffer.write_u32(last);
        buffer.push_u8(0);
        buffer.into_bytes()
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TBranchV13<'a> {
    pub(crate) spec: PrimitiveBranchSpec<'a>,
    pub(crate) entry_count: u64,
    pub(crate) basket: Option<BranchBasketInfo>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TBranchElementV10<'a> {
    pub(crate) spec: ObjectBranchSpec<'a>,
    pub(crate) entry_count: u64,
    pub(crate) basket: Option<BranchBasketInfo>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TBranchObjectV1<'a> {
    pub(crate) spec: ObjectBranchSpec<'a>,
    pub(crate) entry_count: u64,
    pub(crate) basket: Option<BranchBasketInfo>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum TreeBranchRecord<'a> {
    Primitive(TBranchV13<'a>),
    Object(TBranchElementV10<'a>),
    Clones(TBranchObjectV1<'a>),
}

#[derive(Clone, Debug)]
struct EncodedBranch {
    class_name: &'static str,
    payload: Vec<u8>,
    leaf_wrapper_offset: usize,
    leaf_count_ref_offset: Option<usize>,
    leaf_count_branch_index: Option<usize>,
}

impl<'a> TBranchV13<'a> {
    fn basket_total_bytes(self) -> u64 {
        self.basket.map_or(0, |basket| u64::from(basket.nbytes))
    }

    fn encode_body_with_leaf_offset(self) -> (Vec<u8>, usize, Option<usize>) {
        let (leaf_payload, leaf_count_ref_offset) = encode_primitive_leaf_payload(self.spec);
        let leaf_class_name = self.spec.primitive.leaf_class_name();
        let leaf = wrap_object_any_new_class(leaf_class_name, &leaf_payload);
        encode_branch_body_with_leaf(
            self.spec.name,
            self.spec.title,
            self.entry_count,
            self.basket,
            if self.spec.counter_name.is_some() {
                20
            } else {
                0
            },
            0x0040_0000,
            leaf,
        )
        .map_leaf_count_ref(leaf_class_name, leaf_count_ref_offset)
    }

    fn encode_framed_with_leaf_offset(self) -> EncodedBranch {
        let (body, leaf_wrapper_offset, leaf_count_ref_offset) =
            self.encode_body_with_leaf_offset();
        EncodedBranch {
            class_name: Self::CLASS_NAME,
            payload: frame_bytes(Self::VERSION, &body),
            leaf_wrapper_offset: leaf_wrapper_offset.saturating_add(6),
            leaf_count_ref_offset: leaf_count_ref_offset.map(|offset| offset.saturating_add(6)),
            leaf_count_branch_index: self.spec.counter_branch_index,
        }
    }
}

impl RootObjectCodec for TBranchV13<'_> {
    const CLASS_NAME: &'static str = "TBranch";
    const VERSION: i16 = 13;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        let (body, _, _) = (*self).encode_body_with_leaf_offset();
        buffer.extend_from_slice(&body);
    }
}

impl<'a> TBranchElementV10<'a> {
    fn basket_total_bytes(self) -> u64 {
        self.basket.map_or(0, |basket| u64::from(basket.nbytes))
    }

    fn encode_body_with_leaf_offset(self) -> (Vec<u8>, usize) {
        let leaf =
            wrap_object_any_new_class("TLeafElement", &encode_leaf_element_payload(self.spec));
        let (base_body, base_leaf_wrapper_offset) = encode_branch_body_with_leaf(
            self.spec.name,
            self.spec.title,
            self.entry_count,
            self.basket,
            10,
            self.spec.branch_bits,
            leaf,
        );
        let base = frame_bytes(TBranchV13::VERSION, &base_body);

        let mut buffer = WriteBuffer::new();
        buffer.extend_from_slice(&base);
        buffer.write_tstring(self.spec.class_name.as_bytes());
        buffer.write_tstring(b"");
        buffer.write_tstring(b"");
        buffer.write_u32(self.spec.checksum);
        buffer.write_i16(self.spec.class_version);
        buffer.write_i32(-1);
        buffer.write_i32(0);
        buffer.write_i32(-1);
        buffer.write_i32(0);
        buffer.write_u32(0);
        buffer.write_u32(0);

        (
            buffer.into_bytes(),
            base_leaf_wrapper_offset.saturating_add(6),
        )
    }

    fn encode_framed_with_leaf_offset(self) -> EncodedBranch {
        let (body, leaf_wrapper_offset) = self.encode_body_with_leaf_offset();
        EncodedBranch {
            class_name: Self::CLASS_NAME,
            payload: frame_bytes(Self::VERSION, &body),
            leaf_wrapper_offset: leaf_wrapper_offset.saturating_add(6),
            leaf_count_ref_offset: None,
            leaf_count_branch_index: None,
        }
    }
}

impl RootObjectCodec for TBranchElementV10<'_> {
    const CLASS_NAME: &'static str = "TBranchElement";
    const VERSION: i16 = 10;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        let (body, _) = (*self).encode_body_with_leaf_offset();
        buffer.extend_from_slice(&body);
    }
}

impl<'a> TBranchObjectV1<'a> {
    fn basket_total_bytes(self) -> u64 {
        self.basket.map_or(0, |basket| u64::from(basket.nbytes))
    }

    fn encode_body_with_leaf_offset(self) -> (Vec<u8>, usize) {
        let leaf = wrap_object_any_new_class("TLeafObject", &encode_leaf_object_payload(self.spec));
        let (base_body, base_leaf_wrapper_offset) = encode_branch_body_with_leaf(
            self.spec.name,
            self.spec.title,
            self.entry_count,
            self.basket,
            10,
            self.spec.branch_bits,
            leaf,
        );
        let base = frame_bytes(TBranchV13::VERSION, &base_body);

        let mut buffer = WriteBuffer::new();
        buffer.extend_from_slice(&base);
        buffer.write_tstring(self.spec.class_name.as_bytes());

        (
            buffer.into_bytes(),
            base_leaf_wrapper_offset.saturating_add(6),
        )
    }

    fn encode_framed_with_leaf_offset(self) -> EncodedBranch {
        let (body, leaf_wrapper_offset) = self.encode_body_with_leaf_offset();
        EncodedBranch {
            class_name: Self::CLASS_NAME,
            payload: frame_bytes(Self::VERSION, &body),
            leaf_wrapper_offset: leaf_wrapper_offset.saturating_add(6),
            leaf_count_ref_offset: None,
            leaf_count_branch_index: None,
        }
    }
}

impl RootObjectCodec for TBranchObjectV1<'_> {
    const CLASS_NAME: &'static str = "TBranchObject";
    const VERSION: i16 = 1;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        let (body, _) = (*self).encode_body_with_leaf_offset();
        buffer.extend_from_slice(&body);
    }
}

impl TreeBranchRecord<'_> {
    fn basket_total_bytes(self) -> u64 {
        match self {
            Self::Primitive(branch) => branch.basket_total_bytes(),
            Self::Object(branch) => branch.basket_total_bytes(),
            Self::Clones(branch) => branch.basket_total_bytes(),
        }
    }

    fn encode_framed_with_leaf_offset(self) -> EncodedBranch {
        match self {
            Self::Primitive(branch) => branch.encode_framed_with_leaf_offset(),
            Self::Object(branch) => branch.encode_framed_with_leaf_offset(),
            Self::Clones(branch) => branch.encode_framed_with_leaf_offset(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TTreeV20<'a> {
    pub(crate) name: &'a str,
    pub(crate) title: &'a str,
    pub(crate) entry_count: u64,
    pub(crate) tree_key_len: u16,
    pub(crate) branches: &'a [TreeBranchRecord<'a>],
}

impl RootObjectCodec for TTreeV20<'_> {
    const CLASS_NAME: &'static str = "TTree";
    const VERSION: i16 = 20;

    fn encode_into(&self, buffer: &mut WriteBuffer, _context: &mut WriteContext) {
        let basket_total_bytes = self.branches.iter().fold(0_u64, |total, branch| {
            total.saturating_add(branch.basket_total_bytes())
        });

        buffer.extend_from_slice(&encode_framed_object(
            &TNamedV1::new(self.name, self.title).with_bits(0x0000_0008),
        ));
        buffer.extend_from_slice(&encode_framed_object(&TAttLineV2::default()));
        buffer.extend_from_slice(&encode_framed_object(&TAttFillV2::default()));
        buffer.extend_from_slice(&encode_framed_object(&TAttMarkerV3::default()));
        buffer.write_i64(i64::try_from(self.entry_count).unwrap_or(i64::MAX));
        buffer.write_i64(i64::try_from(basket_total_bytes).unwrap_or(i64::MAX));
        buffer.write_i64(i64::try_from(basket_total_bytes).unwrap_or(i64::MAX));
        buffer.write_i64(0);
        buffer.write_i64(0);
        buffer.write_f64(1.0);
        buffer.write_i32(DEFAULT_TREE_TIMER_INTERVAL);
        buffer.write_i32(DEFAULT_TREE_SCAN_FIELD);
        buffer.write_i32(0);
        buffer.write_i32(DEFAULT_TREE_ENTRY_OFFSET_LEN);
        buffer.write_i32(0);
        buffer.write_i64(DEFAULT_TREE_MAX_ENTRIES);
        buffer.write_i64(DEFAULT_TREE_MAX_ENTRY_LOOP);
        buffer.write_i64(0);
        buffer.write_i64(DEFAULT_TREE_AUTO_SAVE);
        buffer.write_i64(DEFAULT_TREE_AUTO_FLUSH);
        buffer.write_i64(DEFAULT_TREE_ESTIMATE);
        // fClusterRangeEnd and fClusterSize are count-based raw arrays.
        // With fNClusterRange == 0, ROOT writes no array payload for either.
        buffer.extend_from_slice(&encode_tio_features_member());

        let array_offset_in_tree = buffer.len().saturating_add(6);
        buffer.extend_from_slice(&encode_branch_array(self, array_offset_in_tree));
        buffer.write_u32(0);
        buffer.write_i32(0);
        buffer.write_i32(0);
        buffer.write_u32(0);
        buffer.write_u32(0);
        buffer.write_u32(0);
        buffer.write_u32(0);
    }
}

fn encode_branch_array(tree: &TTreeV20<'_>, array_offset_in_tree: usize) -> Vec<u8> {
    let mut body = WriteBuffer::new();
    let mut context = WriteContext;
    let mut encoded_branches = tree
        .branches
        .iter()
        .copied()
        .map(TreeBranchRecord::encode_framed_with_leaf_offset)
        .collect::<Vec<_>>();
    let mut leaf_refs = Vec::with_capacity(encoded_branches.len());
    let mut leaf_count_refs = Vec::with_capacity(encoded_branches.len());
    let mut branch_class_refs = std::collections::BTreeMap::<&'static str, WriteClassRef>::new();

    TObjectV1::new(0x0000_4000).encode_into(&mut body, &mut context);
    body.write_tstring(b"");
    body.write_i32(i32::try_from(tree.branches.len()).unwrap_or(i32::MAX));
    body.write_i32(0);
    let branch_array_header_len = body.len();
    let mut simulated_body_len = branch_array_header_len;

    for encoded_branch in &encoded_branches {
        let wrapper_start = simulated_body_len;
        if branch_class_refs.contains_key(encoded_branch.class_name) {
            let leaf_wrapper_start = wrapper_start
                .saturating_add(8)
                .saturating_add(encoded_branch.leaf_wrapper_offset);
            leaf_refs.push(leaf_object_ref(
                tree,
                array_offset_in_tree,
                leaf_wrapper_start,
            ));
            leaf_count_refs.push(leaf_count_object_ref(
                tree,
                array_offset_in_tree,
                leaf_wrapper_start,
            ));
            simulated_body_len = simulated_body_len
                .saturating_add(8)
                .saturating_add(encoded_branch.payload.len());
            continue;
        }

        let leaf_wrapper_start = wrapper_start
            .saturating_add(4)
            .saturating_add(4)
            .saturating_add(encoded_branch.class_name.len())
            .saturating_add(1)
            .saturating_add(encoded_branch.leaf_wrapper_offset);
        leaf_refs.push(leaf_object_ref(
            tree,
            array_offset_in_tree,
            leaf_wrapper_start,
        ));
        leaf_count_refs.push(leaf_count_object_ref(
            tree,
            array_offset_in_tree,
            leaf_wrapper_start,
        ));
        simulated_body_len = simulated_body_len
            .saturating_add(8)
            .saturating_add(encoded_branch.class_name.len())
            .saturating_add(1)
            .saturating_add(encoded_branch.payload.len());
        let wrapper_offset_in_key = usize::from(tree.tree_key_len)
            .saturating_add(array_offset_in_tree)
            .saturating_add(6)
            .saturating_add(wrapper_start);
        branch_class_refs.insert(
            encoded_branch.class_name,
            WriteClassRef::new(u32::try_from(wrapper_offset_in_key).unwrap_or(u32::MAX)),
        );
    }

    for encoded_branch in &mut encoded_branches {
        if let (Some(offset), Some(count_branch_index)) = (
            encoded_branch.leaf_count_ref_offset,
            encoded_branch.leaf_count_branch_index,
        ) {
            let count_ref = leaf_count_refs[count_branch_index];
            encoded_branch.payload[offset..offset + 4].copy_from_slice(&count_ref.to_be_bytes());
        }
    }

    let mut body = WriteBuffer::new();
    let mut context = WriteContext;
    TObjectV1::new(0x0000_4000).encode_into(&mut body, &mut context);
    body.write_tstring(b"");
    body.write_i32(i32::try_from(tree.branches.len()).unwrap_or(i32::MAX));
    body.write_i32(0);
    debug_assert_eq!(body.len(), branch_array_header_len);
    branch_class_refs.clear();
    for encoded_branch in encoded_branches {
        if let Some(class_ref) = branch_class_refs.get(encoded_branch.class_name).copied() {
            let wrapper =
                wrap_object_any_existing_class(class_ref.object_any_tag(), &encoded_branch.payload);
            body.extend_from_slice(&wrapper);
            continue;
        }

        let wrapper = wrap_object_any_new_class(encoded_branch.class_name, &encoded_branch.payload);
        let wrapper_start = body.len();
        body.extend_from_slice(&wrapper);
        let wrapper_offset_in_key = usize::from(tree.tree_key_len)
            .saturating_add(array_offset_in_tree)
            .saturating_add(6)
            .saturating_add(wrapper_start);
        branch_class_refs.insert(
            encoded_branch.class_name,
            WriteClassRef::new(u32::try_from(wrapper_offset_in_key).unwrap_or(u32::MAX)),
        );
    }

    let branches = frame_bytes(TObjArrayV3::VERSION, &body.into_bytes());
    let leaves = encode_fleaf_refs(leaf_refs);

    [branches, leaves].concat()
}

fn encode_branch_body_with_leaf(
    name: &str,
    title: &str,
    entry_count: u64,
    basket: Option<BranchBasketInfo>,
    entry_offset_len: i32,
    branch_bits: u32,
    leaf: Vec<u8>,
) -> (Vec<u8>, usize) {
    const TOBJ_ARRAY_HEADER_LEN: usize = 6 + 10 + 1 + 4 + 4;

    let write_basket = usize::from(basket.is_some());
    let basket_total_bytes = basket.map_or(0, |basket| u64::from(basket.nbytes));

    let mut buffer = WriteBuffer::new();
    buffer.extend_from_slice(&encode_framed_object(
        &TNamedV1::new(name, title).with_bits(branch_bits),
    ));
    buffer.extend_from_slice(&encode_framed_object(&TAttFillV2::default()));
    buffer.write_i32(DEFAULT_BRANCH_COMPRESS);
    buffer.write_i32(DEFAULT_TREE_BASKET_SIZE);
    buffer.write_i32(entry_offset_len);
    buffer.write_i32(i32::try_from(write_basket).unwrap_or(i32::MAX));
    buffer.write_i64(i64::try_from(entry_count).unwrap_or(i64::MAX));
    buffer.extend_from_slice(&encode_framed_object(&TioFeaturesV0::default()));
    buffer.write_i32(0);
    buffer.write_i32(i32::try_from(DEFAULT_BRANCH_MAX_BASKETS).unwrap_or(i32::MAX));
    buffer.write_i32(0);
    buffer.write_i64(i64::try_from(entry_count).unwrap_or(i64::MAX));
    buffer.write_i64(0);
    buffer.write_i64(i64::try_from(basket_total_bytes).unwrap_or(i64::MAX));
    buffer.write_i64(i64::try_from(basket_total_bytes).unwrap_or(i64::MAX));
    buffer.extend_from_slice(&encode_framed_object(&TObjArrayV3::new(Vec::new())));

    let leaf_wrapper_offset = buffer.len().saturating_add(TOBJ_ARRAY_HEADER_LEN);
    buffer.extend_from_slice(&encode_framed_object(&TObjArrayV3::new(vec![leaf])));

    buffer.extend_from_slice(&encode_null_object_array(write_basket.saturating_add(1)));
    write_u32_array(
        &mut buffer,
        DEFAULT_BRANCH_MAX_BASKETS,
        |index| match index {
            0 => basket.map_or(0, |basket| basket.nbytes),
            _ => 0,
        },
    );
    write_i64_array(
        &mut buffer,
        DEFAULT_BRANCH_MAX_BASKETS,
        |index| match index {
            0 => 0,
            1 if basket.is_some() => i64::try_from(entry_count).unwrap_or(i64::MAX),
            _ => 0,
        },
    );
    write_i64_array(
        &mut buffer,
        DEFAULT_BRANCH_MAX_BASKETS,
        |index| match index {
            0 => basket.map_or(0, |basket| {
                i64::try_from(basket.seek_key).unwrap_or(i64::MAX)
            }),
            _ => 0,
        },
    );
    buffer.write_tstring(b"");

    (buffer.into_bytes(), leaf_wrapper_offset)
}

trait BranchLeafOffsetExt {
    fn map_leaf_count_ref(
        self,
        leaf_class_name: &str,
        leaf_count_ref_offset: Option<usize>,
    ) -> (Vec<u8>, usize, Option<usize>);
}

impl BranchLeafOffsetExt for (Vec<u8>, usize) {
    fn map_leaf_count_ref(
        self,
        leaf_class_name: &str,
        leaf_count_ref_offset: Option<usize>,
    ) -> (Vec<u8>, usize, Option<usize>) {
        let (body, leaf_wrapper_offset) = self;
        let absolute_offset = leaf_count_ref_offset.map(|offset| {
            leaf_wrapper_offset
                .saturating_add(8)
                .saturating_add(leaf_class_name.len())
                .saturating_add(1)
                .saturating_add(offset)
        });
        (body, leaf_wrapper_offset, absolute_offset)
    }
}

fn encode_null_object_array(nobjects: usize) -> Vec<u8> {
    let objects = vec![vec![0_u8; 4]; nobjects];
    encode_framed_object(&TObjArrayV3::new(objects))
}

fn encode_fleaf_refs(leaf_refs: Vec<u32>) -> Vec<u8> {
    let objects = leaf_refs
        .into_iter()
        .map(|tag| tag.to_be_bytes().to_vec())
        .collect();
    encode_framed_object(&TObjArrayV3::new(objects))
}

fn encode_tio_features_member() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0_i16.to_be_bytes());
    bytes.extend_from_slice(&encode_framed_object(&TioFeaturesV0::default()));
    bytes
}

fn leaf_object_ref(
    tree: &TTreeV20<'_>,
    array_offset_in_tree: usize,
    leaf_wrapper_start: usize,
) -> u32 {
    u32::try_from(
        usize::from(tree.tree_key_len)
            .saturating_add(array_offset_in_tree)
            .saturating_add(6)
            .saturating_add(leaf_wrapper_start)
            .saturating_add(2),
    )
    .unwrap_or(u32::MAX)
}

fn leaf_count_object_ref(
    tree: &TTreeV20<'_>,
    array_offset_in_tree: usize,
    leaf_wrapper_start: usize,
) -> u32 {
    u32::try_from(
        usize::from(tree.tree_key_len)
            .saturating_add(array_offset_in_tree)
            .saturating_add(6)
            .saturating_add(leaf_wrapper_start)
            .saturating_add(2),
    )
    .unwrap_or(u32::MAX)
}

fn write_u32_array<F>(buffer: &mut WriteBuffer, len: usize, mut value: F)
where
    F: FnMut(usize) -> u32,
{
    buffer.push_u8(1);
    for index in 0..len {
        buffer.write_u32(value(index));
    }
}

fn write_i64_array<F>(buffer: &mut WriteBuffer, len: usize, mut value: F)
where
    F: FnMut(usize) -> i64,
{
    buffer.push_u8(1);
    for index in 0..len {
        buffer.write_i64(value(index));
    }
}

fn encode_primitive_leaf_payload(spec: PrimitiveBranchSpec<'_>) -> (Vec<u8>, Option<usize>) {
    let mut body = WriteBuffer::new();
    let (base, leaf_count_ref_offset) = encode_leaf_base(
        spec.name,
        leaf_title(spec),
        if spec.counter_name.is_some() {
            0
        } else {
            spec.len
        },
        i32::try_from(spec.primitive.byte_width()).unwrap_or(i32::MAX),
        is_unsigned(spec.primitive),
        spec.counter_name.is_some(),
    );
    body.extend_from_slice(&base);
    append_primitive_zero(&mut body, spec.primitive);
    if let Some(maximum) = spec.leaf_max_i32 {
        body.write_i32(maximum);
    } else if let Some(maximum) = spec.leaf_max_u32 {
        body.write_u32(maximum);
    } else if let Some(counter_max) = spec.counter_max {
        append_primitive_count(&mut body, spec.primitive, counter_max);
    } else {
        append_primitive_zero(&mut body, spec.primitive);
    }
    (
        frame_bytes(1, &body.into_bytes()),
        leaf_count_ref_offset.map(|offset| offset.saturating_add(6)),
    )
}

fn encode_leaf_element_payload(spec: ObjectBranchSpec<'_>) -> Vec<u8> {
    let mut body = WriteBuffer::new();
    body.extend_from_slice(
        &encode_leaf_base(spec.name, spec.name.to_owned(), 1, 0, false, false).0,
    );
    body.write_i32(-1);
    body.write_i32(if spec.class_name == "TString" { 65 } else { -1 });
    frame_bytes(1, &body.into_bytes())
}

fn encode_leaf_object_payload(spec: ObjectBranchSpec<'_>) -> Vec<u8> {
    let mut body = WriteBuffer::new();
    body.extend_from_slice(
        &encode_leaf_base(spec.name, spec.class_name.to_owned(), 1, 1, false, false).0,
    );
    body.push_u8(0);
    frame_bytes(4, &body.into_bytes())
}

fn encode_leaf_base(
    name: &str,
    title: String,
    len: usize,
    len_type: i32,
    is_unsigned: bool,
    has_leaf_count: bool,
) -> (Vec<u8>, Option<usize>) {
    let mut body = WriteBuffer::new();
    body.extend_from_slice(&encode_framed_object(&TNamedV1::new(name, title)));
    body.write_i32(i32::try_from(len).unwrap_or(i32::MAX));
    body.write_i32(len_type);
    body.write_i32(0);
    body.push_u8(0);
    body.push_u8(u8::from(is_unsigned));
    let leaf_count_ref_offset = has_leaf_count.then_some(body.len());
    body.write_u32(0);
    (
        frame_bytes(2, &body.into_bytes()),
        leaf_count_ref_offset.map(|offset| offset + 6),
    )
}

fn leaf_title(spec: PrimitiveBranchSpec<'_>) -> String {
    if let Some(counter_name) = spec.counter_name {
        format!("{}[{counter_name}]", spec.name)
    } else if spec.len == 1 {
        spec.name.to_owned()
    } else {
        format!("{}[{}]", spec.name, spec.len)
    }
}

fn append_primitive_zero(buffer: &mut WriteBuffer, primitive: PrimitiveKind) {
    match primitive {
        PrimitiveKind::Int8 | PrimitiveKind::UInt8 | PrimitiveKind::Bool => buffer.push_u8(0),
        PrimitiveKind::Int16 | PrimitiveKind::UInt16 => buffer.write_i16(0),
        PrimitiveKind::Int32 | PrimitiveKind::UInt32 => buffer.write_i32(0),
        PrimitiveKind::Int64 | PrimitiveKind::UInt64 => buffer.write_i64(0),
        PrimitiveKind::Float32 => buffer.write_f32(0.0),
        PrimitiveKind::Float64 => buffer.write_f64(0.0),
    }
}

fn append_primitive_count(buffer: &mut WriteBuffer, primitive: PrimitiveKind, count: usize) {
    match primitive {
        PrimitiveKind::Int8 | PrimitiveKind::UInt8 | PrimitiveKind::Bool => {
            buffer.push_u8(u8::try_from(count).unwrap_or(u8::MAX));
        }
        PrimitiveKind::Int16 | PrimitiveKind::UInt16 => {
            buffer.write_i16(i16::try_from(count).unwrap_or(i16::MAX));
        }
        PrimitiveKind::Int32 | PrimitiveKind::UInt32 => {
            buffer.write_i32(i32::try_from(count).unwrap_or(i32::MAX));
        }
        PrimitiveKind::Int64 | PrimitiveKind::UInt64 => {
            buffer.write_i64(i64::try_from(count).unwrap_or(i64::MAX));
        }
        PrimitiveKind::Float32 => buffer.write_f32(count as f32),
        PrimitiveKind::Float64 => buffer.write_f64(count as f64),
    }
}

fn is_unsigned(primitive: PrimitiveKind) -> bool {
    matches!(
        primitive,
        PrimitiveKind::UInt8
            | PrimitiveKind::UInt16
            | PrimitiveKind::UInt32
            | PrimitiveKind::UInt64
    )
}
