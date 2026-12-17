use super::*;

pub(crate) struct MemberSelection {
    pub(crate) field: FieldHandle,
    pub(crate) sources: BudgetArray<usize>,
}

impl MemberSelection {
    pub(crate) fn whole(root: &FieldHandle, budget: &MemoryBudget) -> Result<Self, Error> {
        let source = root.schema();
        let mut retained = BudgetArray::filled(budget, source.field_count(), false, 0)?;
        retain_subtree(source, root.index, retained.as_mut_slice(), 0)?;
        let sources = retained_fields(budget, retained.as_slice())?;
        let schema = selected_schema(source, sources.as_slice(), budget)?;
        Ok(Self {
            field: schema.field_at(0).expect("one projected root"),
            sources,
        })
    }

    pub(crate) fn prepare(
        root: &FieldHandle,
        budget: &MemoryBudget,
        paths: &[&[&[u8]]],
    ) -> Result<Self, Error> {
        let source = root.schema();
        let invalid = |context| Error::codec(ErrorKind::InvalidRequest, context);
        let mut retained = BudgetArray::filled(budget, source.field_count(), false, 0)?;
        let mut terminals = BudgetArray::filled(budget, paths.len(), 0usize, 0)?;
        if paths.is_empty() {
            return Err(invalid("no member paths selected"));
        }
        for (path, terminal) in paths.iter().zip(terminals.as_mut_slice()) {
            if path.is_empty() || path.len() > 64 {
                return Err(invalid("empty or overly deep member path"));
            }
            let mut field = root.clone();
            for &name in *path {
                retained.as_mut_slice()[field.index] = true;
                let mut matches = field
                    .children()
                    .into_iter()
                    .flatten()
                    .filter(|f| f.name() == name);
                field = matches
                    .next()
                    .ok_or_else(|| invalid("member path is absent from its scope"))?;
                if matches.next().is_some() {
                    return Err(invalid("ambiguous literal member name"));
                }
            }
            *terminal = field.index;
            retain_subtree(source, field.index, retained.as_mut_slice(), 0)?;
        }
        let fields = retained_fields(budget, retained.as_slice())?;
        for &field in fields.as_slice() {
            if source.shape_at(field) == Some(Shape::Variant)
                && source
                    .fields_for(source.child(field).expect("variant scope"))
                    .any(|case| !retained.as_slice()[case.index])
            {
                return Err(invalid(
                    "a variant can only be selected with all of its alternatives",
                ));
            }
        }
        terminals.as_mut_slice().sort_unstable();
        if terminals
            .as_slice()
            .windows(2)
            .any(|pair| pair[0] == pair[1])
        {
            return Err(invalid("duplicate member selection"));
        }
        let schema = selected_schema(source, fields.as_slice(), budget)?;
        Ok(Self {
            field: schema.field_at(0).expect("one projected root"),
            sources: fields,
        })
    }
}

fn retained_fields(budget: &MemoryBudget, retained: &[bool]) -> Result<BudgetArray<usize>, Error> {
    let mut fields = BudgetArray::filled(
        budget,
        retained.iter().filter(|&&keep| keep).count(),
        0usize,
        0,
    )?;
    for (target, index) in fields.as_mut_slice().iter_mut().zip(
        retained
            .iter()
            .enumerate()
            .filter_map(|(i, &keep)| keep.then_some(i)),
    ) {
        *target = index;
    }
    Ok(fields)
}

fn retain_subtree(
    schema: &Schema,
    field: usize,
    retained: &mut [bool],
    depth: usize,
) -> Result<(), Error> {
    if depth > 64 {
        return Err(Error::codec(
            ErrorKind::Unsupported,
            "projected record nesting depth",
        ));
    }
    retained[field] = true;
    if let Some(node) = schema.child(field) {
        for child in schema.fields_for(node) {
            retain_subtree(schema, child.index, retained, depth + 1)?;
        }
    }
    Ok(())
}

fn selected_schema(
    source: &Schema,
    fields: &[usize],
    budget: &MemoryBudget,
) -> Result<Schema, Error> {
    let mut nodes = BudgetArray::filled(budget, source.data.records.as_slice().len(), None, 0)?;
    let mut count = 1;
    for &field in fields {
        if let Some(node) = source.child(field) {
            nodes.as_mut_slice()[node] = Some(count);
            count += 1;
        }
    }
    let mut ranges = BudgetArray::filled(budget, count, (0usize, 0usize), 0)?;
    ranges.as_mut_slice()[0] = (0, 1);
    let records = source.data.records.as_slice();
    for (index, node) in nodes.as_slice().iter().copied().enumerate() {
        if let Some(node) = node {
            let old = records[index].fields;
            let start = fields.partition_point(|&field| field < old.start);
            let end = fields.partition_point(|&field| field < old.start + old.len);
            ranges.as_mut_slice()[node] = (start, end - start);
        }
    }
    let classes = source.metadata_classes();
    let mut dataset_classes = BudgetArray::filled(
        budget,
        classes.len(),
        MetadataClass {
            name: b"",
            version: 0,
            checksum: None,
        },
        0,
    )?;
    for (target, source) in dataset_classes.as_mut_slice().iter_mut().zip(classes) {
        *target = source;
    }
    let mut result = Schema::build_graph(
        budget,
        source.dataset_name(),
        dataset_classes.as_slice(),
        fields.iter().map(|&index| {
            let data = &source.data;
            let field = data.fields.as_slice()[index];
            (
                &data.names.as_slice()[field.start..field.start + field.len],
                field.shape,
                data.class_evidence(field.classes),
                field.child.and_then(|node| nodes.as_slice()[node]),
                source.dimensions_at(index).iter().copied(),
                field.primitive_element,
            )
        }),
        ranges.as_slice().iter().copied(),
    )?;
    let data = Rc::get_mut(&mut result.data).expect("new projected schema");
    for (new, &old) in data.fields.as_mut_slice().iter_mut().zip(fields) {
        new.direct_element = source.data.fields.as_slice()[old].direct_element;
        new.rntuple_record = source.data.fields.as_slice()[old].rntuple_record;
    }
    for (old, index) in records.iter().zip(nodes.as_slice().iter().copied()) {
        if let Some(index) = index {
            data.records.as_mut_slice()[index].optional = old.optional;
        }
    }
    Ok(result)
}
