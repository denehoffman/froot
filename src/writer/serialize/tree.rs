use super::root_file::collect_tree_dynamic_objects;
use super::value::{
    serialize_dynamic_clones_branch_entries, serialize_dynamic_object_branch_entries,
    serialize_jagged_primitive_branch_entries, serialize_string_branch_entries,
};
use super::*;

pub(super) struct BranchBasket {
    pub(super) name: String,
    pub(super) key_len: u16,
    pub(super) nbytes: u32,
    pub(super) seek_key: u64,
    pub(super) seek_pdir: u64,
    pub(super) header: Vec<u8>,
    pub(super) payload: Vec<u8>,
}

pub(super) struct BranchBasketContext<'a> {
    pub(super) path: &'a Path,
    pub(super) tree_name: &'a str,
    pub(super) user_streamers: &'a StreamerRegistry,
    pub(super) user_encoders: &'a [Rc<dyn RootObjectEncoder>],
}

pub(super) struct ClonesBranchWriteContext<'a> {
    pub(super) basket: &'a BranchBasketContext<'a>,
    pub(super) branch_name: &'a str,
}

impl BranchBasket {
    pub(super) fn empty() -> Self {
        Self {
            name: String::new(),
            key_len: 0,
            nbytes: 0,
            seek_key: 0,
            seek_pdir: 0,
            header: Vec::new(),
            payload: Vec::new(),
        }
    }

    pub(super) fn new(
        branch: &PendingBranch,
        context: &BranchBasketContext<'_>,
        entry_count: u64,
        seek_key: u64,
        seek_pdir: u64,
    ) -> Result<Self> {
        let key_len = key_header_len(
            LARGE_KEY_VERSION,
            "TBasket",
            branch.name.as_bytes(),
            context.tree_name.as_bytes(),
            &[0_u8; TBASKET_FIXED_BYTES as usize],
        );
        let (payload, entry_size, data_len) = match &branch.storage {
            PendingBranchStorage::Primitive(branch) => (
                branch.data.clone(),
                u32::try_from(branch.primitive.byte_width().saturating_mul(branch.len))
                    .unwrap_or(u32::MAX),
                branch.data.len(),
            ),
            PendingBranchStorage::JaggedPrimitive(branch) => {
                let payload =
                    serialize_jagged_primitive_branch_entries(branch.entries.as_slice(), key_len);
                (payload.0, 0, payload.1)
            }
            PendingBranchStorage::String(branch) => {
                let payload = serialize_string_branch_entries(branch.entries.as_slice(), key_len);
                (payload.0, 0, payload.1)
            }
            PendingBranchStorage::Object(object_branch) => {
                let payload = serialize_dynamic_object_branch_entries(
                    object_branch.entries.as_slice(),
                    key_len,
                    context.user_streamers,
                    context.user_encoders,
                    context.path,
                    context.tree_name,
                    &branch.name,
                )?;
                (payload.0, 0, payload.1)
            }
            PendingBranchStorage::Clones(clones_branch) => {
                let clones_context = ClonesBranchWriteContext {
                    basket: context,
                    branch_name: &branch.name,
                };
                let payload = serialize_dynamic_clones_branch_entries(
                    &clones_branch.prototype,
                    clones_branch.entries.as_slice(),
                    key_len,
                    &clones_context,
                )?;
                (payload.0, 0, payload.1)
            }
        };
        let header = TBasketHeaderV3 {
            entry_size,
            entry_count,
            key_len,
            payload_len: payload.len(),
            data_len,
        }
        .encode();
        let nbytes =
            u32::from(key_len).saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX));

        Ok(Self {
            name: branch.name.clone(),
            key_len,
            nbytes,
            seek_key,
            seek_pdir,
            header,
            payload,
        })
    }
}

pub(super) fn serialize_tree_payload(
    tree: &PendingTree,
    baskets: &[BranchBasket],
    tree_key_len: u16,
    user_streamers: &StreamerRegistry,
) -> Result<Vec<u8>> {
    let mut dynamic_objects = Vec::new();
    collect_tree_dynamic_objects(&mut dynamic_objects, tree);
    let effective_streamers = dynamic_writer_streamer_registry(&dynamic_objects, user_streamers)?;

    let mut count_branch_maxima_i32 = std::collections::BTreeMap::new();
    let mut count_branch_maxima_u32 = std::collections::BTreeMap::new();
    for branch in &tree.branches {
        if let PendingBranchStorage::JaggedPrimitive(jagged) = &branch.storage {
            let max_count = jagged
                .entries
                .iter()
                .map(|entry| entry.len() / jagged.primitive.byte_width())
                .max()
                .unwrap_or(0);
            match &tree.branches[jagged.count_branch_index].storage {
                PendingBranchStorage::Primitive(primitive)
                    if primitive.primitive == PrimitiveKind::Int32 && primitive.len == 1 =>
                {
                    count_branch_maxima_i32
                        .entry(jagged.count_branch_index)
                        .and_modify(|current: &mut i32| {
                            *current = (*current).max(i32::try_from(max_count).unwrap_or(i32::MAX))
                        })
                        .or_insert(i32::try_from(max_count).unwrap_or(i32::MAX));
                }
                PendingBranchStorage::Primitive(primitive)
                    if primitive.primitive == PrimitiveKind::UInt32 && primitive.len == 1 =>
                {
                    count_branch_maxima_u32
                        .entry(jagged.count_branch_index)
                        .and_modify(|current: &mut u32| {
                            *current = (*current).max(u32::try_from(max_count).unwrap_or(u32::MAX))
                        })
                        .or_insert(u32::try_from(max_count).unwrap_or(u32::MAX));
                }
                _ => {}
            }
        }
    }

    let branches = tree
        .branches
        .iter()
        .enumerate()
        .zip(baskets)
        .map(|((branch_index, branch), basket)| {
            let basket = (tree.entry_count != 0).then_some(BranchBasketInfo {
                nbytes: basket.nbytes,
                seek_key: basket.seek_key,
            });
            match &branch.storage {
                PendingBranchStorage::Primitive(primitive) => {
                    TreeBranchRecord::Primitive(TBranchV13 {
                        spec: PrimitiveBranchSpec {
                            name: &branch.name,
                            title: &branch.title,
                            primitive: primitive.primitive,
                            len: primitive.len,
                            counter_name: None,
                            counter_branch_index: None,
                            counter_max: None,
                            leaf_max_i32: count_branch_maxima_i32.get(&branch_index).copied(),
                            leaf_max_u32: count_branch_maxima_u32.get(&branch_index).copied(),
                        },
                        entry_count: tree.entry_count,
                        basket,
                    })
                }
                PendingBranchStorage::JaggedPrimitive(primitive) => {
                    TreeBranchRecord::Primitive(TBranchV13 {
                        spec: PrimitiveBranchSpec {
                            name: &branch.name,
                            title: &branch.title,
                            primitive: primitive.primitive,
                            len: 1,
                            counter_name: Some(&primitive.count_branch_name),
                            counter_branch_index: Some(primitive.count_branch_index),
                            counter_max: Some(
                                primitive
                                    .entries
                                    .iter()
                                    .map(|entry| entry.len() / primitive.primitive.byte_width())
                                    .max()
                                    .unwrap_or(0),
                            ),
                            leaf_max_i32: None,
                            leaf_max_u32: None,
                        },
                        entry_count: tree.entry_count,
                        basket,
                    })
                }
                PendingBranchStorage::String(string) => {
                    let checksum = effective_streamers
                        .get_latest(string.kind.type_name())
                        .map(|schema| schema.checksum())
                        .unwrap_or(0);
                    TreeBranchRecord::Object(TBranchElementV10 {
                        spec: ObjectBranchSpec {
                            name: &branch.name,
                            title: &branch.title,
                            class_name: string.kind.type_name(),
                            class_version: 2,
                            checksum,
                            branch_bits: BRANCH_BITS_ANY,
                        },
                        entry_count: tree.entry_count,
                        basket,
                    })
                }
                PendingBranchStorage::Object(object) => {
                    let (version, checksum, branch_bits) = effective_streamers
                        .get_latest(object.prototype.class_name())
                        .map(|schema| {
                            (
                                schema.version(),
                                schema.checksum(),
                                branch_bits_for_schema(schema),
                            )
                        })
                        .unwrap_or((1, 0, BRANCH_BITS_ANY));
                    TreeBranchRecord::Object(TBranchElementV10 {
                        spec: ObjectBranchSpec {
                            name: &branch.name,
                            title: &branch.title,
                            class_name: object.prototype.class_name(),
                            class_version: i16::try_from(version).unwrap_or(i16::MAX),
                            checksum,
                            branch_bits,
                        },
                        entry_count: tree.entry_count,
                        basket,
                    })
                }
                PendingBranchStorage::Clones(_clones) => {
                    TreeBranchRecord::Clones(TBranchObjectV1 {
                        spec: ObjectBranchSpec {
                            name: &branch.name,
                            title: &branch.title,
                            class_name: "TClonesArray",
                            class_version: 0,
                            checksum: 0,
                            branch_bits: BRANCH_BITS_OBJECT,
                        },
                        entry_count: tree.entry_count,
                        basket,
                    })
                }
            }
        })
        .collect::<Vec<_>>();

    Ok(encode_framed_object(&TTreeV20 {
        name: &tree.name,
        title: &tree.title,
        entry_count: tree.entry_count,
        tree_key_len,
        branches: &branches,
    }))
}

fn branch_bits_for_schema(schema: &crate::rootio::streamer::StreamerSchema) -> u32 {
    let is_tobject = schema.elements().iter().any(|element| {
        element.name() == "TObject"
            && matches!(
                element.kind(),
                StreamerElementSchemaKind::Base { base_version: 1 }
            )
    });
    if is_tobject {
        BRANCH_BITS_OBJECT
    } else {
        BRANCH_BITS_ANY
    }
}

pub(crate) trait EntryValue {
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()>;

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()>;
}

macro_rules! impl_scalar_branch_element {
    ($ty:ty, $kind:expr, $rust:literal, $encode:expr) => {
        impl tree_private::Sealed for $ty {}
        impl tree_private::ScalarBranchElement for $ty {
            fn primitive_kind() -> PrimitiveKind {
                $kind
            }

            fn rust_type_name() -> &'static str {
                $rust
            }

            fn encode_scalar(self, buffer: &mut Vec<u8>) {
                $encode(self, buffer);
            }
        }

        impl TreeBranchType for $ty {
            fn primitive_kind() -> PrimitiveKind {
                <$ty as tree_private::ScalarBranchElement>::primitive_kind()
            }

            fn storage_len() -> usize {
                1
            }

            fn expected_type() -> ExpectedType {
                <$ty as tree_private::ScalarBranchElement>::expected_type()
            }
        }

        impl JaggedBranchType for $ty {
            fn primitive_kind() -> PrimitiveKind {
                <$ty as tree_private::ScalarBranchElement>::primitive_kind()
            }

            fn expected_type() -> ExpectedType {
                ExpectedType::Description(format!(
                    "{}[]",
                    <$ty as tree_private::ScalarBranchElement>::rust_type_name()
                ))
            }
        }

        impl EntryValue for &$ty {
            fn validate(
                &self,
                tree: &PendingTree,
                index: usize,
                _user_streamers: &StreamerRegistry,
                path: &Path,
                tree_name: &str,
            ) -> Result<()> {
                let branch = &tree.branches[index];
                match &branch.storage {
                    PendingBranchStorage::Primitive(primitive) => {
                        if primitive.primitive
                            == <$ty as tree_private::ScalarBranchElement>::primitive_kind()
                            && primitive.len == 1
                        {
                            Ok(())
                        } else {
                            Err(Error::SchemaMismatch {
                                expected: branch.expected_type(),
                                found: <$ty as tree_private::ScalarBranchElement>::found_type(),
                                context: Box::new(branch_context(path, tree_name, &branch.name)),
                            })
                        }
                    }
                    PendingBranchStorage::JaggedPrimitive(_)
                    | PendingBranchStorage::String(_)
                    | PendingBranchStorage::Object(_)
                    | PendingBranchStorage::Clones(_) => Err(Error::SchemaMismatch {
                        expected: branch.expected_type(),
                        found: <$ty as tree_private::ScalarBranchElement>::found_type(),
                        context: Box::new(branch_context(path, tree_name, &branch.name)),
                    }),
                }
            }

            fn encode_into(
                self,
                tree: &mut PendingTree,
                index: usize,
                _user_streamers: &StreamerRegistry,
                path: &Path,
                tree_name: &str,
            ) -> Result<()> {
                let branch = &mut tree.branches[index];
                let PendingBranchStorage::Primitive(primitive) = &mut branch.storage else {
                    return Err(Error::SchemaMismatch {
                        expected: branch.expected_type(),
                        found: <$ty as tree_private::ScalarBranchElement>::found_type(),
                        context: Box::new(branch_context(path, tree_name, &branch.name)),
                    });
                };
                <$ty as tree_private::ScalarBranchElement>::encode_scalar(
                    *self,
                    &mut primitive.data,
                );
                Ok(())
            }
        }
    };
}

impl_scalar_branch_element!(
    i8,
    PrimitiveKind::Int8,
    "i8",
    |value: i8, buffer: &mut Vec<u8>| {
        buffer.push(value as u8);
    }
);
impl_scalar_branch_element!(
    u8,
    PrimitiveKind::UInt8,
    "u8",
    |value: u8, buffer: &mut Vec<u8>| {
        buffer.push(value);
    }
);
impl_scalar_branch_element!(
    i16,
    PrimitiveKind::Int16,
    "i16",
    |value: i16, buffer: &mut Vec<u8>| {
        write_i16(buffer, value);
    }
);
impl_scalar_branch_element!(
    u16,
    PrimitiveKind::UInt16,
    "u16",
    |value: u16, buffer: &mut Vec<u8>| {
        write_u16(buffer, value);
    }
);
impl_scalar_branch_element!(
    i32,
    PrimitiveKind::Int32,
    "i32",
    |value: i32, buffer: &mut Vec<u8>| {
        write_i32(buffer, value);
    }
);
impl_scalar_branch_element!(
    u32,
    PrimitiveKind::UInt32,
    "u32",
    |value: u32, buffer: &mut Vec<u8>| {
        write_u32(buffer, value);
    }
);
impl_scalar_branch_element!(
    i64,
    PrimitiveKind::Int64,
    "i64",
    |value: i64, buffer: &mut Vec<u8>| {
        write_i64(buffer, value);
    }
);
impl_scalar_branch_element!(
    u64,
    PrimitiveKind::UInt64,
    "u64",
    |value: u64, buffer: &mut Vec<u8>| {
        write_u64(buffer, value);
    }
);
impl_scalar_branch_element!(
    bool,
    PrimitiveKind::Bool,
    "bool",
    |value: bool, buffer: &mut Vec<u8>| {
        buffer.push(u8::from(value));
    }
);
impl_scalar_branch_element!(f32, PrimitiveKind::Float32, "f32", |value: f32,
                                                                 buffer: &mut Vec<
    u8,
>| {
    write_f32(buffer, value);
});
impl_scalar_branch_element!(f64, PrimitiveKind::Float64, "f64", |value: f64,
                                                                 buffer: &mut Vec<
    u8,
>| {
    write_f64(buffer, value);
});

impl<T, const N: usize> tree_private::Sealed for [T; N] where T: tree_private::ScalarBranchElement {}

impl<T, const N: usize> TreeBranchType for [T; N]
where
    T: tree_private::ScalarBranchElement,
{
    fn primitive_kind() -> PrimitiveKind {
        T::primitive_kind()
    }

    fn storage_len() -> usize {
        N
    }

    fn expected_type() -> ExpectedType {
        ExpectedType::Description(format!("[{}; {}]", T::rust_type_name(), N))
    }
}

impl<T, const N: usize> EntryValue for &[T; N]
where
    T: tree_private::ScalarBranchElement,
{
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &tree.branches[index];
        let found = FoundType::Description(format!("[{}; {}]", T::rust_type_name(), N));
        match &branch.storage {
            PendingBranchStorage::Primitive(primitive)
                if primitive.primitive == T::primitive_kind() && primitive.len == N =>
            {
                Ok(())
            }
            _ => Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found,
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            }),
        }
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &mut tree.branches[index];
        let PendingBranchStorage::Primitive(primitive) = &mut branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description(format!("[{}; {}]", T::rust_type_name(), N)),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            });
        };
        for value in self.iter().copied() {
            T::encode_scalar(value, &mut primitive.data);
        }
        Ok(())
    }
}

impl<T> EntryValue for &T
where
    T: ToBranchValue,
{
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let object = self.to_branch_value()?;
        let found = FoundType::Description(object.class_name().to_owned());
        let branch = &tree.branches[index];
        match &branch.storage {
            PendingBranchStorage::Object(object_branch) => {
                if object.class_name() != object_branch.prototype.class_name() {
                    return Err(Error::SchemaMismatch {
                        expected: branch.expected_type(),
                        found,
                        context: Box::new(branch_context(path, tree_name, &branch.name)),
                    });
                }
                validate_object_branch_shape(
                    &object,
                    &object_branch.prototype,
                    path,
                    tree_name,
                    &branch.name,
                )
            }
            PendingBranchStorage::JaggedPrimitive(_)
            | PendingBranchStorage::Primitive(_)
            | PendingBranchStorage::String(_)
            | PendingBranchStorage::Clones(_) => Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found,
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            }),
        }
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let object = self.to_branch_value()?;
        let branch = &mut tree.branches[index];
        match &mut branch.storage {
            PendingBranchStorage::Object(object_branch) => {
                object_branch.entries.push(object);
                Ok(())
            }
            PendingBranchStorage::JaggedPrimitive(_)
            | PendingBranchStorage::Primitive(_)
            | PendingBranchStorage::String(_)
            | PendingBranchStorage::Clones(_) => Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description(object.class_name().to_owned()),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            }),
        }
    }
}

impl<T> EntryValue for Jagged<'_, T>
where
    T: tree_private::ScalarBranchElement,
{
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &tree.branches[index];
        match &branch.storage {
            PendingBranchStorage::JaggedPrimitive(jagged)
                if jagged.primitive == T::primitive_kind() =>
            {
                Ok(())
            }
            _ => Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description(format!("{}[]", T::rust_type_name())),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            }),
        }
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch_name = tree.branches[index].name.clone();
        let (count_branch_index, count_branch_name) = match &tree.branches[index].storage {
            PendingBranchStorage::JaggedPrimitive(jagged) => {
                (jagged.count_branch_index, jagged.count_branch_name.clone())
            }
            _ => {
                return Err(Error::SchemaMismatch {
                    expected: tree.branches[index].expected_type(),
                    found: FoundType::Description(format!("{}[]", T::rust_type_name())),
                    context: Box::new(branch_context(path, tree_name, &branch_name)),
                });
            }
        };

        let count_len = i32::try_from(self.values.len()).map_err(|_| Error::SchemaMismatch {
            expected: ExpectedType::Description("jagged count fitting in i32".to_owned()),
            found: FoundType::Description(format!("{} items", self.values.len())),
            context: Box::new(branch_context(path, tree_name, &count_branch_name)),
        })?;

        let count_branch = &mut tree.branches[count_branch_index];
        let PendingBranchStorage::Primitive(count_primitive) = &mut count_branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: ExpectedType::Description("scalar integer count branch".to_owned()),
                found: FoundType::Description(branch_found_type(count_branch)),
                context: Box::new(branch_context(path, tree_name, &count_branch_name)),
            });
        };
        if count_primitive.primitive != PrimitiveKind::Int32 || count_primitive.len != 1 {
            return Err(Error::SchemaMismatch {
                expected: ExpectedType::Description("scalar Int_t count branch".to_owned()),
                found: FoundType::Description(branch_found_type(count_branch)),
                context: Box::new(branch_context(path, tree_name, &count_branch_name)),
            });
        }
        write_i32(&mut count_primitive.data, count_len);

        let branch = &mut tree.branches[index];
        let PendingBranchStorage::JaggedPrimitive(jagged) = &mut branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description(format!("{}[]", T::rust_type_name())),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            });
        };

        let mut entry = Vec::with_capacity(
            self.values
                .len()
                .saturating_mul(T::primitive_kind().byte_width()),
        );
        for value in self.values.iter().copied() {
            T::encode_scalar(value, &mut entry);
        }
        jagged.entries.push(entry);
        Ok(())
    }
}

impl<T> EntryValue for &[T]
where
    T: ToBranchValue,
{
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &tree.branches[index];
        let PendingBranchStorage::Clones(clones_branch) = &branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description("slice".to_owned()),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            });
        };
        for item in *self {
            let object = item.to_branch_value()?;
            if object.class_name() != clones_branch.prototype.class_name() {
                return Err(Error::SchemaMismatch {
                    expected: branch.expected_type(),
                    found: FoundType::Description(object.class_name().to_owned()),
                    context: Box::new(branch_context(path, tree_name, &branch.name)),
                });
            }
            validate_object_branch_shape(
                &object,
                &clones_branch.prototype,
                path,
                tree_name,
                &branch.name,
            )?;
        }
        Ok(())
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &mut tree.branches[index];
        let PendingBranchStorage::Clones(clones_branch) = &mut branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description("slice".to_owned()),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            });
        };
        let mut entry = Vec::with_capacity(self.len());
        for item in self {
            entry.push(item.to_branch_value()?);
        }
        clones_branch.entries.push(entry);
        Ok(())
    }
}

impl EntryValue for &str {
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &tree.branches[index];
        match &branch.storage {
            PendingBranchStorage::String(string_branch)
                if string_branch.kind == StringKind::TString =>
            {
                Ok(())
            }
            _ => Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Primitive("str".to_owned()),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            }),
        }
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &mut tree.branches[index];
        let PendingBranchStorage::String(string_branch) = &mut branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Primitive("str".to_owned()),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            });
        };
        string_branch.entries.push(self.as_bytes().to_vec());
        Ok(())
    }
}

impl EntryValue for &String {
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        self.as_str()
            .validate(tree, index, user_streamers, path, tree_name)
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        self.as_str()
            .encode_into(tree, index, user_streamers, path, tree_name)
    }
}

pub(super) fn validate_object_branch_shape(
    object: &DynamicObject,
    prototype: &DynamicObject,
    path: &Path,
    tree_name: &str,
    branch_name: &str,
) -> Result<()> {
    if !object.matches_branch_shape(prototype) {
        return Err(Error::SchemaMismatch {
            expected: ExpectedType::Description(prototype.class_name().to_owned()),
            found: FoundType::Description(object.class_name().to_owned()),
            context: Box::new(branch_context(path, tree_name, branch_name)),
        });
    }
    Ok(())
}

pub(super) fn dynamic_object_matches_shape(
    object: &DynamicObject,
    prototype: &DynamicObject,
) -> bool {
    object.fields().len() == prototype.fields().len()
        && object
            .fields()
            .iter()
            .zip(prototype.fields())
            .all(|(field, expected)| {
                field.name() == expected.name()
                    && dynamic_value_matches_shape(field.value(), expected.value())
            })
}

fn dynamic_value_matches_shape(value: &DynamicValue, expected: &DynamicValue) -> bool {
    match (value, expected) {
        (DynamicValue::Bool(_), DynamicValue::Bool(_))
        | (DynamicValue::Int8(_), DynamicValue::Int8(_))
        | (DynamicValue::UInt8(_), DynamicValue::UInt8(_))
        | (DynamicValue::Int16(_), DynamicValue::Int16(_))
        | (DynamicValue::UInt16(_), DynamicValue::UInt16(_))
        | (DynamicValue::Int32(_), DynamicValue::Int32(_))
        | (DynamicValue::UInt32(_), DynamicValue::UInt32(_))
        | (DynamicValue::Int64(_), DynamicValue::Int64(_))
        | (DynamicValue::UInt64(_), DynamicValue::UInt64(_))
        | (DynamicValue::Float32(_), DynamicValue::Float32(_))
        | (DynamicValue::Float64(_), DynamicValue::Float64(_))
        | (DynamicValue::String(_), DynamicValue::String(_)) => true,
        (DynamicValue::Object(value), DynamicValue::Object(expected)) => {
            value.class_name() == expected.class_name()
                && value.fields().len() == expected.fields().len()
                && value
                    .fields()
                    .iter()
                    .zip(expected.fields())
                    .all(|(field, expected_field)| {
                        field.name() == expected_field.name()
                            && dynamic_value_matches_shape(field.value(), expected_field.value())
                    })
        }
        (DynamicValue::Array(values), DynamicValue::Array(expected)) => {
            values.len() == expected.len()
                && values
                    .iter()
                    .zip(expected)
                    .all(|(value, expected)| dynamic_value_matches_shape(value, expected))
        }
        (DynamicValue::Vector(values), DynamicValue::Vector(expected)) => {
            let Some(expected_item) = expected.first() else {
                return values.is_empty();
            };
            values
                .iter()
                .all(|value| dynamic_value_matches_shape(value, expected_item))
        }
        _ => false,
    }
}

macro_rules! impl_tree_entry_tuple {
    ($arity:expr; $($index:tt => $ty:ident : $value:ident),+) => {
        impl<$($ty,)+> tree_private::Sealed for ($($ty,)+)
        where
            $($ty: EntryValue,)+
        {}

        impl<$($ty,)+> TreeEntry for ($($ty,)+)
        where
            $($ty: EntryValue,)+
        {
            fn write_into(self, writer: &mut TreeWriter<'_>) -> Result<()> {
                writer.with_tree_mut(|tree, path| write_tree_entry_tuple($arity, self, tree, path))
            }
        }
    };
}

fn write_tree_entry_tuple<T>(
    arity: usize,
    entry: T,
    tree: &mut PendingTree,
    path: &Path,
) -> Result<()>
where
    T: TreeEntryTuple,
{
    tree.validate_entry_arity(arity, path)?;
    entry.write_values(tree, path)?;
    tree.entry_count = tree.entry_count.saturating_add(1);
    Ok(())
}

trait TreeEntryTuple {
    fn write_values(self, tree: &mut PendingTree, path: &Path) -> Result<()>;
}

macro_rules! impl_tree_entry_tuple_values {
    ($($index:tt => $ty:ident : $value:ident),+) => {
        impl<$($ty,)+> TreeEntryTuple for ($($ty,)+)
        where
            $($ty: EntryValue,)+
        {
            fn write_values(self, tree: &mut PendingTree, path: &Path) -> Result<()> {
                let ($($value,)+) = self;
                $(tree.validate_branch_value($index, &$value, path)?;)+
                $(tree.write_branch_value($index, $value, path)?;)+
                Ok(())
            }
        }
    };
}

impl_tree_entry_tuple_values!(0 => A: a);
impl_tree_entry_tuple_values!(0 => A: a, 1 => B: b);
impl_tree_entry_tuple_values!(0 => A: a, 1 => B: b, 2 => C: c);
impl_tree_entry_tuple_values!(0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d);
impl_tree_entry_tuple_values!(0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d, 4 => E: e);
impl_tree_entry_tuple_values!(0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d, 4 => E: e, 5 => F: f);
impl_tree_entry_tuple!(1; 0 => A: a);
impl_tree_entry_tuple!(2; 0 => A: a, 1 => B: b);
impl_tree_entry_tuple!(3; 0 => A: a, 1 => B: b, 2 => C: c);
impl_tree_entry_tuple!(4; 0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d);
impl_tree_entry_tuple!(5; 0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d, 4 => E: e);
impl_tree_entry_tuple!(6; 0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d, 4 => E: e, 5 => F: f);
