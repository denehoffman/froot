use std::rc::Rc;

use crate::error::unsupported_root_class_with_streamers;
use crate::file::FileState;
use crate::object::Object;
use crate::raw::file::DirectoryHeader;
use crate::raw::key::RawKey;
use crate::root_object::builtin::BuiltinRootObjectClass;
use crate::root_object::dynamic::decode_dynamic_object;
use crate::rootio::streamer::{StreamerRegistry, has_known_custom_streamer};
use crate::{ErrorContext, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TopLevelObjectPlan {
    BuiltIn(BuiltinRootObjectClass),
    Dynamic,
    Custom,
}

impl TopLevelObjectPlan {
    pub(crate) fn classify(
        class_name: &str,
        available_versions: Option<Vec<i16>>,
        context: ErrorContext,
    ) -> Result<Self> {
        if let Some(class) = BuiltinRootObjectClass::from_class_name(class_name) {
            return Ok(Self::BuiltIn(class));
        }

        if has_known_custom_streamer(class_name) {
            if available_versions
                .as_ref()
                .is_some_and(|versions| !versions.is_empty())
            {
                return Ok(Self::Custom);
            }
            return Err(unsupported_root_class_with_streamers(
                class_name,
                available_versions,
                None,
                context,
            ));
        }

        if available_versions.is_none() {
            return Err(unsupported_root_class_with_streamers(
                class_name, None, None, context,
            ));
        }

        Ok(Self::Dynamic)
    }

    pub(crate) fn needs_payload(self) -> bool {
        match self {
            Self::BuiltIn(class) => class.needs_payload(),
            Self::Dynamic | Self::Custom => true,
        }
    }

    pub(crate) fn needs_streamer_registry(self) -> bool {
        match self {
            Self::BuiltIn(class) => class.needs_streamer_registry(),
            Self::Dynamic => true,
            Self::Custom => false,
        }
    }

    pub(crate) fn decode_payload_object(
        self,
        payload: &[u8],
        raw: &RawKey,
        path: &str,
        state: Rc<FileState>,
        registry: Option<&StreamerRegistry>,
    ) -> Result<Object> {
        match self {
            Self::BuiltIn(class) => {
                class.decode_payload_object(payload, raw, path, state, registry)
            }
            Self::Dynamic => {
                let registry =
                    registry.expect("dynamic top-level decoding requires streamer registry");
                match decode_dynamic_object(
                    payload,
                    raw.class_name(),
                    raw.name(),
                    raw.title(),
                    raw.payload_offset(),
                    registry,
                ) {
                    Ok(object) => Ok(Object::Dynamic(object)),
                    Err(error) => {
                        let versions = state
                            .streamer_versions(raw.class_name())
                            .unwrap_or_default();
                        let Some((_, decoder)) =
                            state.user_decoder_for_versions(raw.class_name(), &versions)
                        else {
                            return Err(error);
                        };
                        decoder
                            .decode_object(payload, raw.name(), raw.title(), raw.payload_offset())
                            .map(Object::Dynamic)
                    }
                }
            }
            Self::Custom => {
                let versions = state
                    .streamer_versions(raw.class_name())
                    .unwrap_or_default();
                let (version, decoder) = state
                    .user_decoder_for_versions(raw.class_name(), &versions)
                    .ok_or_else(|| {
                        unsupported_root_class_with_streamers(
                            raw.class_name(),
                            (!versions.is_empty()).then_some(versions.clone()),
                            Some(state.user_decoder_versions(raw.class_name()))
                                .filter(|decoder_versions| !decoder_versions.is_empty()),
                            ErrorContext::default().with_class_name(raw.class_name().to_owned()),
                        )
                    })?;
                decoder
                    .decode_object(payload, raw.name(), raw.title(), raw.payload_offset())
                    .map_err(|error| {
                        error.with_context(
                            ErrorContext::default()
                                .with_class_name(raw.class_name().to_owned())
                                .with_class_version(version),
                        )
                    })
                    .map(Object::Dynamic)
            }
        }
    }

    pub(crate) fn decode_directory_object(
        self,
        state: Rc<FileState>,
        file_version: u32,
        header: DirectoryHeader,
        path: String,
        name: String,
        title: String,
    ) -> Object {
        match self {
            Self::BuiltIn(class) => {
                class.decode_directory_object(state, file_version, header, path, name, title)
            }
            Self::Dynamic | Self::Custom => {
                unreachable!("payload-backed objects are never decoded as directories")
            }
        }
    }

    pub(crate) fn is_directory_only(self) -> bool {
        matches!(self, Self::BuiltIn(BuiltinRootObjectClass::DirectoryFile))
    }
}
