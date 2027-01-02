//! Keep keyring 3's storage format without enabling its optional async backend.
#[cfg(target_os = "windows")]
pub(crate) use keyring::{Entry, Error, Result};

#[cfg(target_os = "linux")]
pub(crate) use linux::{Entry, Error, Result};

#[cfg(target_os = "linux")]
mod linux {
    use dbus_secret_service::{
        EncryptionType, Error as ServiceError, Item, SearchItemsResult, SecretService,
    };
    pub(crate) use keyring_core::{Error, Result};
    use std::collections::HashMap;

    fn platform(error: ServiceError) -> Error {
        Error::PlatformFailure(Box::new(error))
    }

    fn classify(error: ServiceError) -> Error {
        match error {
            ServiceError::Locked | ServiceError::NoResult | ServiceError::Prompt => {
                Error::NoStorageAccess(Box::new(error))
            }
            _ => platform(error),
        }
    }

    // Only an empty search permits fallback. Callers need the ambiguity
    // classification alone, so don't fetch metadata for competing items.
    fn unique<T>(mut items: impl Iterator<Item = T>) -> Result<T> {
        let item = items.next().ok_or(Error::NoEntry)?;
        if items.next().is_some() {
            return Err(Error::Ambiguous(Vec::new()));
        }
        Ok(item)
    }

    fn select<T>(matches: SearchItemsResult<T>) -> Result<(T, bool)> {
        let candidates = matches
            .unlocked
            .into_iter()
            .map(|item| (item, false))
            .chain(matches.locked.into_iter().map(|item| (item, true)));
        unique(candidates)
    }

    pub(crate) struct Entry {
        service: String,
        username: String,
    }

    impl Entry {
        pub(crate) fn new(service: &str, username: &str) -> Result<Self> {
            Ok(Self {
                service: service.into(),
                username: username.into(),
            })
        }

        fn legacy_attributes(&self) -> HashMap<&str, &str> {
            HashMap::from([
                ("service", self.service.as_str()),
                ("username", self.username.as_str()),
            ])
        }

        fn attributes(&self) -> HashMap<&str, &str> {
            let mut attributes = self.legacy_attributes();
            attributes.insert("target", "default");
            attributes
        }

        fn with_item<T>(
            &self,
            service: &SecretService,
            apply: impl FnOnce(&Item<'_>) -> Result<T>,
        ) -> Result<T> {
            let matches = service.search_items(self.attributes()).map_err(classify)?;
            match select(matches) {
                Ok((item, locked)) => {
                    if locked {
                        item.unlock().map_err(classify)?;
                    }
                    apply(&item)
                }
                Err(Error::NoEntry) => {
                    // Pre-target entries are only eligible in the default collection.
                    let collection = service.get_default_collection().map_err(classify)?;
                    let items = collection
                        .search_items(self.legacy_attributes())
                        .map_err(classify)?;
                    let item = unique(items.into_iter())?;
                    // Like keyring 3, apply the legacy operation without requesting an unlock.
                    apply(&item)
                }
                Err(error) => Err(error),
            }
        }

        pub(crate) fn get_password(&self) -> Result<String> {
            self.with_item(&connect()?, |item| {
                keyring_core::error::decode_password(item.get_secret().map_err(classify)?)
            })
        }

        pub(crate) fn delete_credential(&self) -> Result<()> {
            self.with_item(&connect()?, |item| item.delete().map_err(classify))
        }

        pub(crate) fn set_password(&self, password: &str) -> Result<()> {
            let bytes = password.as_bytes();
            let service = connect()?;
            match self.with_item(&service, |item| {
                item.set_secret(bytes, "text/plain").map_err(classify)
            }) {
                Err(Error::NoEntry) => {}
                result => return result,
            }
            let collection = service.get_default_collection().map_err(classify)?;
            if collection.is_locked().map_err(classify)? {
                collection.unlock().map_err(classify)?;
            }
            let mut attributes = self.attributes();
            attributes.insert("application", "rust-keyring");
            let label = format!(
                "{}@{}:default (keyring v3.6.3)",
                self.username, self.service
            );
            collection
                .create_item(&label, attributes, bytes, true, "text/plain")
                .map_err(platform)?;
            Ok(())
        }
    }

    fn connect() -> Result<SecretService> {
        SecretService::connect(EncryptionType::Dh).map_err(platform)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn lookup_scopes_exclude_application() {
            let entry = Entry::new("svc", "user").unwrap();
            let mut expected = HashMap::from([("service", "svc"), ("username", "user")]);
            assert_eq!(entry.legacy_attributes(), expected);
            expected.insert("target", "default");
            assert_eq!(entry.attributes(), expected);
        }

        #[test]
        fn only_absence_allows_fallback_or_creation() {
            let search = |unlocked, locked| select(SearchItemsResult { unlocked, locked });
            assert!(matches!(search(vec![], vec![]), Err(Error::NoEntry)));
            assert_eq!(search(vec![1], vec![]).unwrap(), (1, false));
            assert_eq!(search(vec![], vec![1]).unwrap(), (1, true));
            for result in [
                search(vec![1], vec![2]),
                search(vec![1, 2], vec![]),
                search(vec![], vec![1, 2]),
            ] {
                assert!(matches!(result, Err(Error::Ambiguous(_))));
            }
            assert!(matches!(
                unique([1, 2].into_iter()),
                Err(Error::Ambiguous(_))
            ));
        }

        #[test]
        fn storage_errors_remain_distinct_from_missing_entries() {
            for error in [
                ServiceError::Locked,
                ServiceError::NoResult,
                ServiceError::Prompt,
            ] {
                assert!(matches!(classify(error), Error::NoStorageAccess(_)));
            }
            assert!(matches!(
                platform(ServiceError::Prompt),
                Error::PlatformFailure(_)
            ));
        }
    }
}
