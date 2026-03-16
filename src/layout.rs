use crate::dynamic::{DynamicField, DynamicObject, DynamicValue};
use crate::tree::SplitFieldSpec;
use crate::{Error, ErrorContext, ExpectedType, FoundType, Result};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LayoutField {
    name: String,
    title: String,
    value: LayoutValue,
}

impl LayoutField {
    pub(crate) fn new(
        name: impl Into<String>,
        title: impl Into<String>,
        value: LayoutValue,
    ) -> Self {
        Self {
            name: name.into(),
            title: title.into(),
            value,
        }
    }

    pub(crate) fn into_dynamic_field(self) -> DynamicField {
        DynamicField::new(self.name, self.title, self.value.into_dynamic_value())
    }

    pub(crate) fn into_value(self) -> LayoutValue {
        self.value
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LayoutObject {
    class_name: String,
    name: String,
    title: String,
    fields: Vec<LayoutField>,
}

impl LayoutObject {
    pub(crate) fn new(
        class_name: impl Into<String>,
        name: impl Into<String>,
        title: impl Into<String>,
        fields: Vec<LayoutField>,
    ) -> Self {
        Self {
            class_name: class_name.into(),
            name: name.into(),
            title: title.into(),
            fields,
        }
    }

    pub(crate) fn into_dynamic_object(self) -> DynamicObject {
        DynamicObject::new(
            self.class_name,
            self.name,
            self.title,
            self.fields
                .into_iter()
                .map(LayoutField::into_dynamic_field)
                .collect(),
        )
    }

    pub(crate) fn named(
        class_name: impl Into<String>,
        name: impl Into<String>,
        title: impl Into<String>,
    ) -> Self {
        Self::new(class_name, name, title, Vec::new())
    }

    pub(crate) fn push_field(&mut self, field: LayoutField) {
        self.fields.push(field);
    }

    pub(crate) fn into_fields(self) -> Vec<LayoutField> {
        self.fields
    }

    pub(crate) fn from_dynamic_object(object: DynamicObject) -> Self {
        Self {
            class_name: object.class_name().to_owned(),
            name: object.name().to_owned(),
            title: object.title().to_owned(),
            fields: object
                .fields()
                .iter()
                .map(|field| {
                    LayoutField::new(
                        field.name().to_owned(),
                        field.title().to_owned(),
                        LayoutValue::from(field.value().clone()),
                    )
                })
                .collect(),
        }
    }
}

pub(crate) fn layout_objects_into_dynamic(objects: Vec<LayoutObject>) -> Vec<DynamicObject> {
    objects
        .into_iter()
        .map(LayoutObject::into_dynamic_object)
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LayoutValue {
    Scalar(DynamicValue),
    Object(LayoutObject),
    Array(Vec<LayoutValue>),
    Vector(Vec<LayoutValue>),
    Map(Vec<(LayoutValue, LayoutValue)>),
}

impl LayoutValue {
    pub(crate) fn scalar(value: DynamicValue) -> Self {
        Self::Scalar(value)
    }

    pub(crate) fn object(object: LayoutObject) -> Self {
        Self::Object(object)
    }

    pub(crate) fn array(values: Vec<LayoutValue>) -> Self {
        Self::Array(values)
    }

    pub(crate) fn vector(values: Vec<LayoutValue>) -> Self {
        Self::Vector(values)
    }

    pub(crate) fn map(values: Vec<(LayoutValue, LayoutValue)>) -> Self {
        Self::Map(values)
    }

    pub(crate) fn into_dynamic_value(self) -> DynamicValue {
        match self {
            Self::Scalar(value) => value,
            Self::Object(object) => DynamicValue::from(object.into_dynamic_object()),
            Self::Array(values) => DynamicValue::from(
                values
                    .into_iter()
                    .map(LayoutValue::into_dynamic_value)
                    .collect::<Vec<_>>(),
            ),
            Self::Vector(values) => DynamicValue::Vector(
                values
                    .into_iter()
                    .map(LayoutValue::into_dynamic_value)
                    .collect::<Vec<_>>(),
            ),
            Self::Map(values) => DynamicValue::Map(
                values
                    .into_iter()
                    .map(|(key, value)| (key.into_dynamic_value(), value.into_dynamic_value()))
                    .collect(),
            ),
        }
    }
}

impl From<DynamicValue> for LayoutValue {
    fn from(value: DynamicValue) -> Self {
        match value {
            DynamicValue::Object(object) => {
                Self::Object(LayoutObject::from_dynamic_object(*object))
            }
            DynamicValue::Array(values) => {
                Self::Array(values.into_iter().map(LayoutValue::from).collect())
            }
            DynamicValue::Vector(values) => {
                Self::Vector(values.into_iter().map(LayoutValue::from).collect())
            }
            DynamicValue::Map(values) => Self::Map(
                values
                    .into_iter()
                    .map(|(key, value)| (LayoutValue::from(key), LayoutValue::from(value)))
                    .collect(),
            ),
            other => Self::Scalar(other),
        }
    }
}

pub(crate) fn build_split_layout_object<F>(
    spec: &crate::tree::SplitObjectSpec,
    context: &ErrorContext,
    resolve_leaf: &mut F,
) -> Result<DynamicObject>
where
    F: FnMut(&str) -> Result<DynamicValue>,
{
    let fields = build_split_layout_fields(spec.fields(), context, resolve_leaf)?;
    Ok(LayoutObject::new(
        spec.class_name().to_owned(),
        spec.name().to_owned(),
        spec.title().to_owned(),
        fields,
    )
    .into_dynamic_object())
}

fn build_split_layout_fields<F>(
    specs: &[SplitFieldSpec],
    context: &ErrorContext,
    resolve_leaf: &mut F,
) -> Result<Vec<LayoutField>>
where
    F: FnMut(&str) -> Result<DynamicValue>,
{
    let mut fields = Vec::with_capacity(specs.len());
    for field in specs {
        match field {
            SplitFieldSpec::Leaf { name, branch_name } => {
                fields.push(LayoutField::new(
                    name.clone(),
                    "",
                    LayoutValue::scalar(resolve_leaf(branch_name)?),
                ));
            }
            SplitFieldSpec::ObjectArray { name, object } => {
                fields.push(LayoutField::new(
                    name.clone(),
                    "",
                    LayoutValue::array(build_split_layout_object_array(
                        object,
                        context,
                        resolve_leaf,
                    )?),
                ));
            }
            SplitFieldSpec::Object { name, object } => {
                let nested_fields =
                    build_split_layout_fields(object.fields(), context, resolve_leaf)?;
                fields.push(LayoutField::new(
                    name.clone(),
                    "",
                    LayoutValue::object(LayoutObject::new(
                        object.class_name().to_owned(),
                        object.name().to_owned(),
                        object.title().to_owned(),
                        nested_fields,
                    )),
                ));
            }
        }
    }
    Ok(fields)
}

fn build_split_layout_object_array<F>(
    spec: &crate::tree::SplitObjectSpec,
    context: &ErrorContext,
    resolve_leaf: &mut F,
) -> Result<Vec<LayoutValue>>
where
    F: FnMut(&str) -> Result<DynamicValue>,
{
    let columns = build_split_layout_array_columns(spec.fields(), context, resolve_leaf)?;
    let len = columns.first().map_or(0, LayoutArrayColumn::len);
    if columns.iter().any(|column| column.len() != len) {
        return Err(Error::SchemaMismatch {
            expected: ExpectedType::Description(
                "matching split object-array field lengths".to_owned(),
            ),
            found: FoundType::Description("mismatched split object-array field lengths".to_owned()),
            context: Box::new(context.clone()),
        });
    }

    let mut items = Vec::with_capacity(len);
    for index in 0..len {
        let item_fields = columns
            .iter()
            .map(|column| column.field_at(index))
            .collect();
        items.push(LayoutValue::object(LayoutObject::new(
            spec.class_name().to_owned(),
            String::new(),
            String::new(),
            item_fields,
        )));
    }
    Ok(items)
}

fn build_split_layout_array_columns<F>(
    specs: &[SplitFieldSpec],
    context: &ErrorContext,
    resolve_leaf: &mut F,
) -> Result<Vec<LayoutArrayColumn>>
where
    F: FnMut(&str) -> Result<DynamicValue>,
{
    let mut columns = Vec::with_capacity(specs.len());
    for field in specs {
        match field {
            SplitFieldSpec::Leaf { name, branch_name } => {
                let DynamicValue::Array(values) = resolve_leaf(branch_name)? else {
                    return Err(Error::SchemaMismatch {
                        expected: ExpectedType::Description("split object-array leaf".to_owned()),
                        found: FoundType::Description(
                            "non-array split object-array leaf".to_owned(),
                        ),
                        context: Box::new(context.clone()),
                    });
                };
                columns.push(LayoutArrayColumn::Values {
                    name: name.clone(),
                    values: values.into_iter().map(LayoutValue::scalar).collect(),
                });
            }
            SplitFieldSpec::ObjectArray { name, object } => {
                columns.push(LayoutArrayColumn::Values {
                    name: name.clone(),
                    values: build_split_layout_object_array(object, context, resolve_leaf)?,
                });
            }
            SplitFieldSpec::Object { name, object } => {
                columns.push(LayoutArrayColumn::Objects {
                    name: name.clone(),
                    class_name: object.class_name().to_owned(),
                    columns: build_split_layout_array_columns(
                        object.fields(),
                        context,
                        resolve_leaf,
                    )?,
                });
            }
        }
    }
    Ok(columns)
}

enum LayoutArrayColumn {
    Values {
        name: String,
        values: Vec<LayoutValue>,
    },
    Objects {
        name: String,
        class_name: String,
        columns: Vec<LayoutArrayColumn>,
    },
}

impl LayoutArrayColumn {
    fn len(&self) -> usize {
        match self {
            Self::Values { values, .. } => values.len(),
            Self::Objects { columns, .. } => columns.first().map_or(0, Self::len),
        }
    }

    fn field_at(&self, index: usize) -> LayoutField {
        match self {
            Self::Values { name, values } => {
                LayoutField::new(name.clone(), "", values[index].clone())
            }
            Self::Objects {
                name,
                class_name,
                columns,
            } => LayoutField::new(
                name.clone(),
                "",
                LayoutValue::object(LayoutObject::new(
                    class_name.clone(),
                    String::new(),
                    String::new(),
                    columns
                        .iter()
                        .map(|column| column.field_at(index))
                        .collect(),
                )),
            ),
        }
    }
}
