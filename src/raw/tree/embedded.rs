use super::*;
use crate::rootio::streamer::{StreamerElementSchemaKind, StreamerSchema};

pub(super) const ATT_MARKER_FIELDS: &[EmbeddedFieldSpec] = &[
    EmbeddedFieldSpec::new("fMarkerColor", EmbeddedFieldKind::I16),
    EmbeddedFieldSpec::new("fMarkerStyle", EmbeddedFieldKind::I16),
    EmbeddedFieldSpec::new("fMarkerSize", EmbeddedFieldKind::F32),
];

pub(super) const TIO_FEATURES_FIELDS: &[EmbeddedFieldSpec] =
    &[EmbeddedFieldSpec::new("fIOBits", EmbeddedFieldKind::U8)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct EmbeddedFieldSpec {
    name: &'static str,
    kind: EmbeddedFieldKind,
}

impl EmbeddedFieldSpec {
    const fn new(name: &'static str, kind: EmbeddedFieldKind) -> Self {
        Self { name, kind }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EmbeddedFieldKind {
    U8,
    I16,
    F32,
}

impl TreeCursor<'_> {
    pub(super) fn read_tnamed(&mut self, section: &'static str) -> Result<NamedFields> {
        let frame = self.read_frame(section, "TNamed")?;
        self.expect_version("TNamed", frame, 1)?;
        self.read_tobject(section)?;
        let name = self.read_tstring(section)?;
        let title = self.read_tstring(section)?;
        self.finish_frame(frame, "TNamed payload")?;
        Ok(NamedFields { name, title })
    }

    pub(super) fn read_tobject(&mut self, section: &'static str) -> Result<()> {
        let _version = self.read_u16(section)?;
        let _unique_id = self.read_u32(section)?;
        let bits = self.read_u32(section)?;
        if bits & OBJECT_REFERENCED_BIT != 0 {
            let _pid = self.read_u16(section)?;
        }
        Ok(())
    }

    pub(super) fn read_att_line(&mut self, section: &'static str) -> Result<()> {
        let frame = self.read_frame(section, "TAttLine")?;
        self.expect_version("TAttLine", frame, 2)?;
        let _color = self.read_i16(section)?;
        let _style = self.read_i16(section)?;
        let _width = self.read_i16(section)?;
        self.finish_frame(frame, "TAttLine payload")
    }

    pub(super) fn read_att_fill(&mut self, section: &'static str) -> Result<()> {
        let frame = self.read_frame(section, "TAttFill")?;
        self.expect_version("TAttFill", frame, 2)?;
        let _color = self.read_i16(section)?;
        let _style = self.read_i16(section)?;
        self.finish_frame(frame, "TAttFill payload")
    }

    pub(super) fn read_att_marker(&mut self, section: &'static str) -> Result<()> {
        let frame = self.read_frame(section, "TAttMarker")?;
        if frame.version == 3 {
            let _color = self.read_i16(section)?;
            let _style = self.read_i16(section)?;
            let _size = self.read_f32(section)?;
            return self.finish_frame(frame, "TAttMarker payload");
        }

        self.read_embedded_class_with_streamer_fallback(
            section,
            "TAttMarker",
            frame,
            ATT_MARKER_FIELDS,
            "TAttMarker payload",
        )
    }

    pub(super) fn read_tio_features(&mut self, section: &'static str) -> Result<()> {
        let next = self.peek_u32(section)?;
        if next & BYTE_COUNT_MASK == 0 {
            let version_offset = self.offset();
            let version = self.read_i16(section)?;
            if version != 0 {
                return Err(unsupported_root_class_version(
                    "ROOT::TIOFeatures",
                    version,
                    self.state.streamer_versions("ROOT::TIOFeatures"),
                    None,
                    self.context_at(version_offset)
                        .with_class_name("ROOT::TIOFeatures")
                        .with_class_version(version),
                ));
            }
        }

        let frame = self.read_frame(section, "ROOT::TIOFeatures")?;
        if frame.version == 0 {
            let _checksum = self.read_u32(section)?;
            let _bits = self.read_u8(section)?;
            return self.finish_frame(frame, "ROOT::TIOFeatures payload");
        }

        self.read_embedded_class_with_streamer_fallback(
            section,
            "ROOT::TIOFeatures",
            frame,
            TIO_FEATURES_FIELDS,
            "ROOT::TIOFeatures payload",
        )
    }

    pub(super) fn expect_version(
        &self,
        class_name: &str,
        frame: Frame,
        expected: i16,
    ) -> Result<()> {
        if frame.version != expected {
            return Err(unsupported_root_class_version(
                class_name,
                frame.version,
                self.state.streamer_versions(class_name),
                None,
                self.context_at(frame.start_offset)
                    .with_class_name(class_name)
                    .with_class_version(frame.version),
            ));
        }
        Ok(())
    }

    fn read_embedded_class_with_streamer_fallback(
        &mut self,
        section: &'static str,
        class_name: &'static str,
        frame: Frame,
        fields: &[EmbeddedFieldSpec],
        payload_name: &'static str,
    ) -> Result<()> {
        let schema = self.lookup_embedded_schema(class_name, frame)?;
        if !schema_supports_embedded_fields(&schema, fields) {
            return Err(unsupported_root_class_version(
                class_name,
                frame.version,
                self.state.streamer_versions(class_name),
                None,
                self.context_at(frame.start_offset)
                    .with_class_name(class_name)
                    .with_class_version(frame.version),
            ));
        }

        for field in fields {
            self.read_embedded_field(*field, section)?;
        }

        self.finish_frame(frame, payload_name)
    }

    fn lookup_embedded_schema(
        &self,
        class_name: &'static str,
        frame: Frame,
    ) -> Result<StreamerSchema> {
        let registry = self
            .state
            .streamer_registry()
            .map_err(|error| error.with_context(self.context_at(frame.start_offset)))?;

        registry
            .get_exact(class_name, i32::from(frame.version))
            .cloned()
            .ok_or_else(|| {
                unsupported_root_class_version(
                    class_name,
                    frame.version,
                    self.state.streamer_versions(class_name),
                    None,
                    self.context_at(frame.start_offset)
                        .with_class_name(class_name)
                        .with_class_version(frame.version),
                )
            })
    }

    fn read_embedded_field(
        &mut self,
        field: EmbeddedFieldSpec,
        section: &'static str,
    ) -> Result<()> {
        match field.kind {
            EmbeddedFieldKind::U8 => {
                let _value = self.read_u8(section)?;
            }
            EmbeddedFieldKind::I16 => {
                let _value = self.read_i16(section)?;
            }
            EmbeddedFieldKind::F32 => {
                let _value = self.read_f32(section)?;
            }
        }

        Ok(())
    }
}

fn schema_supports_embedded_fields(schema: &StreamerSchema, fields: &[EmbeddedFieldSpec]) -> bool {
    if schema.elements().len() != fields.len() {
        return false;
    }

    schema
        .elements()
        .iter()
        .zip(fields.iter())
        .all(|(element, field)| {
            matches!(element.kind(), StreamerElementSchemaKind::BasicType)
                && element.array_dim() == 0
                && element.array_length() == 0
                && element.name() == field.name
                && embedded_field_type_name(field.kind)
                    == normalize_root_type_name(element.type_name())
        })
}

fn embedded_field_type_name(kind: EmbeddedFieldKind) -> &'static str {
    match kind {
        EmbeddedFieldKind::U8 => "unsigned char",
        EmbeddedFieldKind::I16 => "short",
        EmbeddedFieldKind::F32 => "float",
    }
}

fn normalize_root_type_name(type_name: &str) -> &str {
    match type_name {
        "UChar_t" => "unsigned char",
        "Short_t" => "short",
        "Float_t" => "float",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::{ATT_MARKER_FIELDS, TIO_FEATURES_FIELDS, schema_supports_embedded_fields};
    use crate::rootio::streamer::{StreamerElementSchema, StreamerSchema};

    #[test]
    fn embedded_schema_matches_att_marker_v2_layout() {
        let schema = StreamerSchema::for_test(
            "TAttMarker",
            2,
            vec![
                StreamerElementSchema::basic_type_for_test("fMarkerColor", "short"),
                StreamerElementSchema::basic_type_for_test("fMarkerStyle", "short"),
                StreamerElementSchema::basic_type_for_test("fMarkerSize", "float"),
            ],
        );

        assert!(schema_supports_embedded_fields(&schema, ATT_MARKER_FIELDS));
    }

    #[test]
    fn embedded_schema_matches_tio_features_v1_layout() {
        let schema = StreamerSchema::for_test(
            "ROOT::TIOFeatures",
            1,
            vec![StreamerElementSchema::basic_type_for_test(
                "fIOBits",
                "unsigned char",
            )],
        );

        assert!(schema_supports_embedded_fields(
            &schema,
            TIO_FEATURES_FIELDS
        ));
    }

    #[test]
    fn embedded_schema_rejects_incompatible_field_layout() {
        let schema = StreamerSchema::for_test(
            "TAttMarker",
            2,
            vec![
                StreamerElementSchema::basic_type_for_test("fMarkerColor", "short"),
                StreamerElementSchema::basic_type_for_test("fMarkerStyle", "short"),
                StreamerElementSchema::basic_type_for_test("fMarkerSize", "double"),
            ],
        );

        assert!(!schema_supports_embedded_fields(&schema, ATT_MARKER_FIELDS));
    }
}
