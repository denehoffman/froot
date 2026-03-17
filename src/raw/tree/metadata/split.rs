use super::*;

impl BranchRecord {
    pub(in crate::raw::tree) fn into_public(
        self,
        state: Rc<FileState>,
        tree_path: &str,
    ) -> Vec<Branch> {
        self.into_public_with_prefix(state, tree_path, None)
    }

    pub(in crate::raw::tree) fn collect_split_objects(self) -> Vec<SplitObjectSpec> {
        self.collect_split_objects_with_prefix(None)
    }

    fn collect_split_objects_with_prefix(self, prefix: Option<&str>) -> Vec<SplitObjectSpec> {
        let full_name =
            if let Some(prefix) = prefix.filter(|_| looks_like_split_base_wrapper(&self.name)) {
                prefix.to_owned()
            } else {
                flatten_split_name(prefix, &self.name)
            };
        if self.split_children.is_empty() {
            return Vec::new();
        }

        let mut fields = Vec::new();
        let mut nested = Vec::new();
        for child in self.split_children {
            let child_field_name = split_child_name(&full_name, &child.name);
            if child.split_children.is_empty() {
                let branch_name = flatten_split_name(Some(&full_name), &child.name);
                fields.push(SplitFieldSpec::leaf(child_field_name, branch_name));
            } else if looks_like_split_object_array(&child) {
                nested.extend(
                    child
                        .clone()
                        .collect_split_objects_with_prefix(Some(&full_name)),
                );
                let object = split_object_array_item_spec(
                    child.into_split_object_with_prefix(Some(&full_name)),
                );
                fields.push(SplitFieldSpec::object_array(child_field_name, object));
            } else if looks_like_split_base_wrapper(&child.name) {
                let mut objects = child.collect_split_objects_with_prefix(Some(&full_name));
                let base = objects.remove(0);
                fields.extend(base.fields().iter().cloned());
                nested.extend(objects);
            } else {
                nested.extend(
                    child
                        .clone()
                        .collect_split_objects_with_prefix(Some(&full_name)),
                );
                let object = child.into_split_object_with_prefix(Some(&full_name));
                fields.push(SplitFieldSpec::object(child_field_name, object));
            }
        }

        let mut objects = vec![SplitObjectSpec::new(
            full_name,
            self.title,
            self.object_class_name
                .unwrap_or_else(|| "ROOT split object".to_owned()),
            fields,
        )];
        objects.extend(nested);
        objects
    }

    fn into_split_object_with_prefix(self, prefix: Option<&str>) -> SplitObjectSpec {
        let full_name =
            if let Some(prefix) = prefix.filter(|_| looks_like_split_base_wrapper(&self.name)) {
                prefix.to_owned()
            } else {
                flatten_split_name(prefix, &self.name)
            };
        let mut fields = Vec::new();
        for child in self.split_children {
            let child_field_name = split_child_name(&full_name, &child.name);
            if child.split_children.is_empty() {
                let branch_name = flatten_split_name(Some(&full_name), &child.name);
                fields.push(SplitFieldSpec::leaf(child_field_name, branch_name));
            } else if looks_like_split_object_array(&child) {
                fields.push(SplitFieldSpec::object_array(
                    child_field_name,
                    split_object_array_item_spec(
                        child.into_split_object_with_prefix(Some(&full_name)),
                    ),
                ));
            } else if looks_like_split_base_wrapper(&child.name) {
                let base = child.into_split_object_with_prefix(Some(&full_name));
                fields.extend(base.fields().iter().cloned());
            } else {
                fields.push(SplitFieldSpec::object(
                    child_field_name,
                    child.into_split_object_with_prefix(Some(&full_name)),
                ));
            }
        }

        SplitObjectSpec::new(
            full_name,
            self.title,
            self.object_class_name
                .unwrap_or_else(|| "ROOT split object".to_owned()),
            fields,
        )
    }

    fn into_public_with_prefix(
        self,
        state: Rc<FileState>,
        tree_path: &str,
        prefix: Option<&str>,
    ) -> Vec<Branch> {
        let full_name =
            if let Some(prefix) = prefix.filter(|_| looks_like_split_base_wrapper(&self.name)) {
                prefix.to_owned()
            } else {
                flatten_split_name(prefix, &self.name)
            };

        if !self.split_children.is_empty() {
            return self
                .split_children
                .into_iter()
                .flat_map(|child| {
                    child.into_public_with_prefix(Rc::clone(&state), tree_path, Some(&full_name))
                })
                .collect();
        }

        let leaf = self
            .leaf
            .expect("non-split public branch records always carry a leaf");
        let counter_name = leaf.counter_name.as_deref().map(|counter_name| {
            flatten_split_name(
                full_name.rsplit_once('.').map(|(parent, _)| parent),
                counter_name,
            )
        });
        let header = BranchHeader::new(
            format!("{tree_path}/{full_name}"),
            full_name,
            self.title,
            self.class_name,
        );

        let branch = match (leaf.kind, counter_name) {
            (LeafKind::Primitive(primitive), Some(counter_name)) => Branch::from_jagged(
                state,
                header,
                primitive,
                counter_name,
                self.entry_count,
                self.baskets,
            ),
            (LeafKind::Primitive(primitive), None) => Branch::from_primitive(
                state,
                header,
                primitive,
                leaf.len,
                self.uses_offset_layout,
                self.entry_count,
                self.baskets,
            ),
            (LeafKind::String(kind), None) => {
                Branch::from_string(state, header, kind, self.entry_count, self.baskets)
            }
            (LeafKind::String(_), Some(_)) => {
                unreachable!("string count leaves are rejected earlier")
            }
            (LeafKind::Object, None) => {
                if self.object_class_name.as_deref() == Some("TClonesArray") {
                    Branch::from_clones_array(state, header, self.entry_count, self.baskets)
                } else if let Some(object_class_name) = self.object_class_name {
                    Branch::from_object(
                        state,
                        header,
                        object_class_name,
                        self.object_class_version,
                        self.entry_count,
                        self.baskets,
                    )
                } else {
                    unreachable!("object leaf should always carry an object class name")
                }
            }
            (LeafKind::Object, Some(_)) => {
                unreachable!("object count leaves are rejected earlier")
            }
        };

        vec![branch]
    }
}

fn strip_fixed_array_suffix(name: &str) -> &str {
    let Some(open) = name.rfind('[') else {
        return name;
    };
    let Some(close_rel) = name[open..].find(']') else {
        return name;
    };
    let close = open + close_rel;
    if close != name.len() - 1 {
        return name;
    }
    let width = &name[(open + 1)..close];
    if width.is_empty() || !width.chars().all(|ch| ch.is_ascii_digit()) {
        return name;
    }
    &name[..open]
}

fn flatten_split_name(prefix: Option<&str>, name: &str) -> String {
    let stripped = strip_fixed_array_suffix(name);
    let Some(prefix) = prefix else {
        return strip_split_class_qualifiers(stripped).to_owned();
    };

    if stripped == prefix {
        return stripped.to_owned();
    }
    if let Some(remainder) = stripped
        .strip_prefix(prefix)
        .and_then(|remainder| remainder.strip_prefix('.'))
    {
        return format!("{prefix}.{}", strip_split_class_qualifiers(remainder));
    }

    if let Some(parent_suffix) = prefix.split_once('.').map(|(_, suffix)| suffix)
        && let Some(remainder) = stripped
            .strip_prefix(parent_suffix)
            .and_then(|remainder| remainder.strip_prefix('.'))
    {
        return format!("{prefix}.{}", strip_split_class_qualifiers(remainder));
    }

    let tail = prefix.rsplit('.').next().unwrap_or(prefix);
    let child_name = stripped
        .strip_prefix(tail)
        .and_then(|remainder| remainder.strip_prefix('.'))
        .unwrap_or(stripped);
    format!("{prefix}.{}", strip_split_class_qualifiers(child_name))
}

fn split_child_name(prefix: &str, name: &str) -> String {
    let stripped = strip_fixed_array_suffix(name);
    let tail = prefix.rsplit('.').next().unwrap_or(prefix);
    let child_name = stripped
        .strip_prefix(prefix)
        .and_then(|remainder| remainder.strip_prefix('.'))
        .or_else(|| {
            prefix
                .split_once('.')
                .map(|(_, suffix)| suffix)
                .and_then(|suffix| stripped.strip_prefix(suffix))
                .and_then(|remainder| remainder.strip_prefix('.'))
        })
        .or_else(|| {
            stripped
                .strip_prefix(tail)
                .and_then(|remainder| remainder.strip_prefix('.'))
        })
        .unwrap_or(stripped);
    strip_split_class_qualifiers(child_name).to_owned()
}

fn strip_split_class_qualifiers(mut name: &str) -> &str {
    while let Some((head, tail)) = name.split_once('.') {
        let looks_like_class = head.contains("::")
            || head
                .chars()
                .next()
                .map(|ch| ch.is_ascii_uppercase())
                .unwrap_or(false);
        if !looks_like_class {
            break;
        }
        name = tail;
    }
    name
}

fn looks_like_split_base_wrapper(name: &str) -> bool {
    strip_fixed_array_suffix(name)
        .chars()
        .next()
        .map(|ch| ch.is_ascii_uppercase())
        .unwrap_or(false)
        || name.contains("::")
}

fn looks_like_split_object_array(branch: &BranchRecord) -> bool {
    let Some(leaf) = branch.leaf.as_ref() else {
        return false;
    };
    leaf.counter_name.is_none()
        && leaf.name.ends_with('_')
        && !branch.split_children.is_empty()
        && branch.split_children.iter().all(|child| {
            child.split_children.is_empty()
                && child.leaf.as_ref().is_some_and(|child_leaf| {
                    child_leaf.counter_name.as_deref() == Some(leaf.name.as_str())
                })
        })
}

fn split_object_array_item_spec(mut object: SplitObjectSpec) -> SplitObjectSpec {
    if let Some(item_class_name) = vector_object_type_name(object.class_name()) {
        object = SplitObjectSpec::new(
            object.name().to_owned(),
            object.title().to_owned(),
            item_class_name.to_owned(),
            object.fields().to_vec(),
        );
    }
    object
}

fn vector_object_type_name(type_name: &str) -> Option<&str> {
    let trimmed = type_name.trim();
    let inner = trimmed
        .strip_prefix("vector<")
        .and_then(|rest| rest.strip_suffix('>'))?
        .trim();
    if inner.is_empty() || inner.starts_with("vector<") || is_builtin_vector_item(inner) {
        return None;
    }
    Some(inner)
}

fn is_builtin_vector_item(type_name: &str) -> bool {
    matches!(
        type_name,
        "bool"
            | "char"
            | "unsigned char"
            | "short"
            | "unsigned short"
            | "int"
            | "unsigned int"
            | "long long"
            | "unsigned long long"
            | "float"
            | "double"
            | "TString"
    )
}
