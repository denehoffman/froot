use super::*;
use crate::objects::binding::BoundObject;
use crate::{KeyDescriptor, LoadedObject};

/// Explicit transformations for a semantic copy. By default the key
/// name, raw title, exact cycle, and payload class are preserved.
#[derive(Clone, Copy, Default)]
pub struct KeyCopyOptions<'a> {
    pub name: Option<&'a [u8]>,
    pub title: Option<&'a [u8]>,
    pub cycle: Option<KeyCycle>,
    /// Supply a qualified target and a mapped value to change payload class or schema.
    pub conversion: Option<(EncodeTarget<'a>, RecordView<'a>)>,
}

struct ObjectKey<'a> {
    name: &'a [u8],
    title: &'a [u8],
    cycle: KeyCycle,
    kept: bool,
}

impl<W: Write + Seek> MultiFileWriter<W> {
    pub(in crate::writer) fn write_named_object<T: crate::NamedObject>(
        &mut self,
        directory: &DirectoryHandle,
        name: &[u8],
        value: &T,
    ) -> Result<(), WriteError> {
        self.check_open()?;
        let result = (|| {
            let directory = check_handle(&self.owner, &directory.0)?;
            let object = value.bind(&self.budget, &EncoderRegistry::standard())?;
            self.write_value_key(
                directory,
                ObjectKey {
                    name,
                    title: b"",
                    cycle: KeyCycle::default(),
                    kept: false,
                },
                &object,
            )
        })();
        result.map_err(|error| self.with_progress(error))
    }

    /// Re-encode a named object supplied with its source key.
    /// The supplied value must be the object loaded from that key.
    pub fn copy_object(
        &mut self,
        directory: &DirectoryHandle,
        source: &KeyDescriptor<'_>,
        value: &LoadedObject,
        options: KeyCopyOptions<'_>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.check_open()?;
        self.copy_object_inner(directory, source, value, options, registry)
            .map_err(|error| self.with_progress(error))
    }

    fn copy_object_inner(
        &mut self,
        directory: &DirectoryHandle,
        source: &KeyDescriptor<'_>,
        value: &LoadedObject,
        options: KeyCopyOptions<'_>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        let directory = check_handle(&self.owner, &directory.0)?;
        if !value.matches_key(source) {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "object was not loaded from the source key",
                source.offset(),
                0,
            )
            .into());
        }
        let object = if let Some((target, input)) = options.conversion {
            BoundObject::bind_record(&self.budget, registry, target, input, false)?
        } else {
            BoundObject::from_loaded(&self.budget, registry, value, false)?
        };
        self.write_value_key(
            directory,
            ObjectKey {
                name: options.name.unwrap_or_else(|| source.name()),
                title: options.title.unwrap_or_else(|| source.title()),
                cycle: options
                    .cycle
                    .unwrap_or_else(|| KeyCycle::Exact(source.cycle())),
                kept: source.is_kept(),
            },
            &object,
        )
    }

    fn write_value_key(
        &mut self,
        directory: usize,
        key: ObjectKey<'_>,
        object: &BoundObject<'_>,
    ) -> Result<(), WriteError> {
        let ObjectKey {
            name,
            title,
            cycle,
            kept,
        } = key;
        let mut pending = self.prepare_key(directory, name, title, object.class.name, cycle)?;
        pending.key.kept = kept;
        let mut count = 0usize;
        object.visit_declarations(&mut |_| {
            count = count.checked_add(1).ok_or_else(|| {
                Error::codec(ErrorKind::ResourceLimit, "named object declaration count")
            })?;
            Ok(())
        })?;
        let mut classes = BudgetArray::empty_slots(&self.budget, count)?;
        let mut slots = classes.as_mut_slice().iter_mut();
        object.visit_declarations(&mut |class| {
            *slots.next().expect("counted declarations") = Some(class);
            Ok(())
        })?;
        let incoming = classes.as_slice().iter().flatten().copied();
        // The first standalone key can replace the initial tree profile.
        // A subsequent dataset adds its full declarations when registered.
        let catalogue = if self.target_count == 0
            && self.ntuple_count == 0
            && self.written_classes().next().is_none()
        {
            declarations(
                &self.budget,
                &[],
                metadata::object_classes().chain(incoming),
            )?
        } else {
            declarations(&self.budget, self.declarations.classes.as_slice(), incoming)?
        };
        let offset = self.extent;
        let decoded = object
            .size()
            .map_err(|cause| Error::io("measuring named object", offset, 0, cause))?;
        let record = KeyRecord {
            class: object.class.name,
            name,
            title,
            decoded,
            body: KeyBody::Value(object),
        };
        let location = self.location(&pending.key, offset);
        let header = record.header_bytes(location.wide());
        check_extent(
            offset,
            self.remaining_output(None, catalogue.as_ref().unwrap_or(&self.declarations))?
                + (2 * header + decoded) as u64,
        )?;
        let growth = self
            .compression
            .as_ref()
            .map(|compression| compression.reserve(&self.budget, decoded, header + decoded, offset))
            .transpose()?;
        self.check_cancelled("writing named object")?;
        if let Some(growth) = growth {
            self.compression
                .as_mut()
                .expect("compression workspace")
                .apply(growth);
        }
        let mut output = Encoder {
            sink: self.destination.as_mut().expect("writer destination"),
            pos: offset,
            base: offset,
        };
        let result = record.write_in(&mut output, location, self.compression.as_mut());
        let end = output.pos;
        let payload = result.map_err(|error| self.fail(error.into()))?;
        self.extent = end;
        self.check_cancelled("accepting named object")?;
        pending.key.seek = offset;
        pending.key.payload = payload;
        pending.key.target = KeyTarget::Written {
            class: object.class,
            declarations: classes,
        };
        self.insert_key(pending);
        self.index_bytes += header as u64;
        if let Some(catalogue) = catalogue {
            self.declarations = catalogue;
        }
        Ok(())
    }
}
