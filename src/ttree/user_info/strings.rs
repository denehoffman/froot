//! Homogeneous views over the common UserInfo collection representation.
use super::collections::UserInfoValue;

/// A stored TMap with string or null objects, in serialized order.
#[derive(Clone, Copy)]
pub struct UserInfoStringMap<'a>(UserInfoValue<'a>);

/// A TMap with string keys and nested string lists, such as DecayProductMap.
#[derive(Clone, Copy)]
pub struct UserInfoStringListMap<'a>(UserInfoValue<'a>);

/// One stored string key and its list of string values.
#[derive(Clone, Copy)]
pub struct UserInfoStringListPair<'a> {
    pub key: Option<&'a [u8]>,
    pub value: Option<UserInfoStringList<'a>>,
}

/// The byte-exact key and value of a TMap link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserInfoStringPair<'a> {
    pub key: Option<&'a [u8]>,
    pub value: Option<&'a [u8]>,
}

/// A nested TList with string or null objects and their original link options.
#[derive(Clone, Copy)]
pub struct UserInfoStringList<'a>(UserInfoValue<'a>);

/// The byte-exact value and option of one nested TList link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserInfoStringElement<'a> {
    pub value: Option<&'a [u8]>,
    pub option: &'a [u8],
}

impl<'a> UserInfoValue<'a> {
    pub(super) fn string_map(self) -> Option<UserInfoStringMap<'a>> {
        self.pairs()?
            .all(|(key, value)| {
                [key, value]
                    .into_iter()
                    .flatten()
                    .all(|item| item.string_bytes().is_some())
            })
            .then_some(UserInfoStringMap(self))
    }

    pub(super) fn string_list_map(self) -> Option<UserInfoStringListMap<'a>> {
        let mut has_list = false;
        for (key, value) in self.pairs()? {
            if let Some(key) = key {
                key.string_bytes()?;
            }
            if let Some(value) = value {
                value.string_list()?;
                has_list = true;
            }
        }
        has_list.then_some(UserInfoStringListMap(self))
    }

    pub(super) fn string_list(self) -> Option<UserInfoStringList<'a>> {
        self.entries()?
            .all(|(item, _)| item.is_none_or(|item| item.string_bytes().is_some()))
            .then_some(UserInfoStringList(self))
    }
}

impl<'a> UserInfoStringListMap<'a> {
    pub fn name_bytes(self) -> &'a [u8] {
        self.0.name_bytes()
    }

    pub fn pairs(self) -> impl ExactSizeIterator<Item = UserInfoStringListPair<'a>> {
        self.0
            .pairs()
            .expect("validated map")
            .map(|(key, value)| UserInfoStringListPair {
                key: key.and_then(UserInfoValue::string_bytes),
                value: value.map(UserInfoStringList),
            })
    }
}

impl<'a> UserInfoStringMap<'a> {
    pub fn name_bytes(self) -> &'a [u8] {
        self.0.name_bytes()
    }

    pub fn pairs(self) -> impl ExactSizeIterator<Item = UserInfoStringPair<'a>> {
        self.0
            .pairs()
            .expect("validated map")
            .map(|(key, value)| UserInfoStringPair {
                key: key.and_then(UserInfoValue::string_bytes),
                value: value.and_then(UserInfoValue::string_bytes),
            })
    }
}

impl<'a> UserInfoStringList<'a> {
    pub fn name_bytes(self) -> &'a [u8] {
        self.0.name_bytes()
    }

    pub fn entries(self) -> impl ExactSizeIterator<Item = UserInfoStringElement<'a>> {
        self.0
            .entries()
            .expect("validated list")
            .map(|(value, option)| UserInfoStringElement {
                value: value.and_then(UserInfoValue::string_bytes),
                option,
            })
    }
}
