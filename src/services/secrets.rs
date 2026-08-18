use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

use async_trait::async_trait;
use google_drive3::yup_oauth2::storage::{TokenInfo, TokenStorage, TokenStorageError};
use thiserror::Error;

const SERVICE: &str = "dev.command-register";
pub const GOOGLE_CLIENT_CREDENTIALS: &str = "google-client-credentials";
const GOOGLE_TOKEN_PREFIX: &str = "google-oauth-token";

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("the operating system credential store is unavailable: {0}")]
    Keyring(#[from] keyring::Error),
}

pub trait SecretStore: Clone + Send + Sync + 'static {
    fn set(&self, key: &str, secret: &str) -> Result<(), SecretError>;
    fn get(&self, key: &str) -> Result<Option<String>, SecretError>;
    fn delete(&self, key: &str) -> Result<(), SecretError>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct KeyringSecretStore;

impl SecretStore for KeyringSecretStore {
    fn set(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        keyring::Entry::new(SERVICE, key)?.set_password(secret)?;
        Ok(())
    }

    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        match keyring::Entry::new(SERVICE, key)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        match keyring::Entry::new(SERVICE, key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct KeyringTokenStorage<S: SecretStore = KeyringSecretStore> {
    secrets: S,
}

impl<S: SecretStore> KeyringTokenStorage<S> {
    pub fn new(secrets: S) -> Self {
        Self { secrets }
    }

    pub fn clear_known_token(&self) -> Result<(), SecretError> {
        self.secrets.delete(&token_key(&[
            "https://www.googleapis.com/auth/drive.appdata",
        ]))
    }
}

#[async_trait]
impl<S: SecretStore> TokenStorage for KeyringTokenStorage<S> {
    async fn set(
        &self,
        scopes: &[&str],
        token: TokenInfo,
    ) -> Result<(), TokenStorageError> {
        let value =
            serde_json::to_string(&token).map_err(|error| storage_error(error.to_string()))?;
        self.secrets
            .set(&token_key(scopes), &value)
            .map_err(|error| storage_error(error.to_string()))
    }

    async fn get(&self, scopes: &[&str]) -> Option<TokenInfo> {
        self.secrets
            .get(&token_key(scopes))
            .ok()
            .flatten()
            .and_then(|value| serde_json::from_str(&value).ok())
    }
}

fn token_key(scopes: &[&str]) -> String {
    let mut scopes = scopes.to_vec();
    scopes.sort_unstable();
    let mut hasher = DefaultHasher::new();
    scopes.hash(&mut hasher);
    format!("{GOOGLE_TOKEN_PREFIX}-{:016x}", hasher.finish())
}

fn storage_error(message: String) -> TokenStorageError {
    TokenStorageError::Other(message.into())
}

#[cfg(test)]
pub mod test_support {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
    };

    use super::*;

    #[derive(Clone, Default)]
    pub struct MemorySecretStore(Arc<Mutex<HashMap<String, String>>>);

    impl SecretStore for MemorySecretStore {
        fn set(&self, key: &str, secret: &str) -> Result<(), SecretError> {
            self.0
                .lock()
                .unwrap()
                .insert(key.to_owned(), secret.to_owned());
            Ok(())
        }

        fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
            Ok(self.0.lock().unwrap().get(key).cloned())
        }

        fn delete(&self, key: &str) -> Result<(), SecretError> {
            self.0.lock().unwrap().remove(key);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use google_drive3::yup_oauth2::storage::TokenStorage;

    use super::{test_support::MemorySecretStore, *};

    #[tokio::test]
    async fn stores_tokens_outside_app_data() {
        let storage = KeyringTokenStorage::new(MemorySecretStore::default());
        let token = TokenInfo {
            access_token: Some("access".into()),
            refresh_token: Some("refresh".into()),
            expires_at: None,
            id_token: None,
        };

        storage.set(&["scope"], token.clone()).await.unwrap();

        assert_eq!(storage.get(&["scope"]).await, Some(token));
    }
}
