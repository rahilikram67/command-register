use std::{future::Future, io::Cursor, pin::Pin};

use chrono::{DateTime, Utc};
use google_drive3::{
    api::{File as DriveFile, Scope},
    hyper_rustls, hyper_util,
    yup_oauth2::{
        self, ApplicationSecret, InstalledFlowAuthenticator, InstalledFlowReturnMethod,
        authenticator_delegate::InstalledFlowDelegate,
    },
    DriveHub,
};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    models::AppData,
    services::secrets::{
        GOOGLE_CLIENT_CREDENTIALS, KeyringTokenStorage, SecretError, SecretStore,
    },
};

const BACKUP_FILE: &str = "command-register-backup.json";
const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct GoogleCredentials {
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BackupEnvelope {
    pub schema_version: u32,
    pub created_at: DateTime<Utc>,
    pub data: AppData,
}

impl BackupEnvelope {
    pub fn new(data: AppData) -> Self {
        Self {
            schema_version: 1,
            created_at: Utc::now(),
            data,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, GoogleDriveError> {
        Ok(serde_json::to_vec_pretty(self)?)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, GoogleDriveError> {
        let backup: Self = serde_json::from_slice(bytes)?;
        if backup.schema_version != 1 {
            return Err(GoogleDriveError::UnsupportedBackup(
                backup.schema_version,
            ));
        }
        Ok(backup)
    }
}

#[derive(Debug, Error)]
pub enum GoogleDriveError {
    #[error("Google Drive credentials have not been configured")]
    NotConfigured,
    #[error("client ID and client secret are required")]
    InvalidCredentials,
    #[error("no Command Register backup exists in Google Drive")]
    BackupNotFound,
    #[error("unsupported backup schema version {0}")]
    UnsupportedBackup(u32),
    #[error("credential store error: {0}")]
    Secret(#[from] SecretError),
    #[error("invalid stored credentials: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Google authentication failed: {0}")]
    Auth(String),
    #[error("Google Drive request failed: {0}")]
    Drive(String),
    #[error("could not open a web browser: {0}")]
    Browser(String),
}

#[derive(Clone, Debug)]
pub struct GoogleDriveService<S: SecretStore> {
    secrets: S,
}

impl<S: SecretStore> GoogleDriveService<S> {
    pub fn new(secrets: S) -> Self {
        Self { secrets }
    }

    pub fn is_configured(&self) -> Result<bool, GoogleDriveError> {
        Ok(self.secrets.get(GOOGLE_CLIENT_CREDENTIALS)?.is_some())
    }

    pub async fn connect(&self, credentials: GoogleCredentials) -> Result<(), GoogleDriveError> {
        if credentials.client_id.trim().is_empty() || credentials.client_secret.trim().is_empty() {
            return Err(GoogleDriveError::InvalidCredentials);
        }
        self.secrets.set(
            GOOGLE_CLIENT_CREDENTIALS,
            &serde_json::to_string(&credentials)?,
        )?;
        let result = async {
            let authenticator = self.authenticator(&credentials).await?;
            authenticator
                .token(&[DRIVE_SCOPE])
                .await
                .map_err(|error| GoogleDriveError::Auth(error.to_string()))?;
            Ok(())
        }
        .await;
        if result.is_err() {
            let _ = self.secrets.delete(GOOGLE_CLIENT_CREDENTIALS);
        }
        result
    }

    pub async fn backup(&self, data: AppData) -> Result<DateTime<Utc>, GoogleDriveError> {
        let envelope = BackupEnvelope::new(data);
        let bytes = envelope.encode()?;
        let hub = self.hub().await?;
        let existing = find_backup_id(&hub).await?;
        let media_type: mime::Mime = "application/json"
            .parse()
            .map_err(|error: mime::FromStrError| GoogleDriveError::Drive(error.to_string()))?;

        if let Some(id) = existing {
            hub.files()
                .update(DriveFile::default(), &id)
                .add_scope(Scope::Appdata)
                .upload(Cursor::new(bytes), media_type)
                .await
                .map_err(|error| GoogleDriveError::Drive(error.to_string()))?;
        } else {
            let metadata = DriveFile {
                name: Some(BACKUP_FILE.into()),
                parents: Some(vec!["appDataFolder".into()]),
                ..DriveFile::default()
            };
            hub.files()
                .create(metadata)
                .add_scope(Scope::Appdata)
                .upload(Cursor::new(bytes), media_type)
                .await
                .map_err(|error| GoogleDriveError::Drive(error.to_string()))?;
        }
        Ok(envelope.created_at)
    }

    pub async fn restore(&self) -> Result<BackupEnvelope, GoogleDriveError> {
        let hub = self.hub().await?;
        let id = find_backup_id(&hub)
            .await?
            .ok_or(GoogleDriveError::BackupNotFound)?;
        let (response, _) = hub
            .files()
            .get(&id)
            .param("alt", "media")
            .add_scope(Scope::Appdata)
            .doit()
            .await
            .map_err(|error| GoogleDriveError::Drive(error.to_string()))?;
        let bytes = response
            .into_body()
            .collect()
            .await
            .map_err(|error| GoogleDriveError::Drive(error.to_string()))?
            .to_bytes();
        BackupEnvelope::decode(&bytes)
    }

    pub fn disconnect(&self) -> Result<(), GoogleDriveError> {
        self.secrets.delete(GOOGLE_CLIENT_CREDENTIALS)?;
        KeyringTokenStorage::new(self.secrets.clone()).clear_known_token()?;
        Ok(())
    }

    fn credentials(&self) -> Result<GoogleCredentials, GoogleDriveError> {
        let value = self
            .secrets
            .get(GOOGLE_CLIENT_CREDENTIALS)?
            .ok_or(GoogleDriveError::NotConfigured)?;
        Ok(serde_json::from_str(&value)?)
    }

    async fn authenticator(
        &self,
        credentials: &GoogleCredentials,
    ) -> Result<
        yup_oauth2::authenticator::Authenticator<
            hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>,
        >,
        GoogleDriveError,
    > {
        let secret = ApplicationSecret {
            client_id: credentials.client_id.clone(),
            client_secret: credentials.client_secret.clone(),
            auth_uri: "https://accounts.google.com/o/oauth2/auth".into(),
            token_uri: "https://oauth2.googleapis.com/token".into(),
            redirect_uris: vec!["http://localhost".into()],
            ..ApplicationSecret::default()
        };

        InstalledFlowAuthenticator::builder(secret, InstalledFlowReturnMethod::HTTPRedirect)
            .flow_delegate(Box::new(BrowserDelegate))
            .with_storage(Box::new(KeyringTokenStorage::new(self.secrets.clone())))
            .build()
            .await
            .map_err(|error| GoogleDriveError::Auth(error.to_string()))
    }

    async fn hub(
        &self,
    ) -> Result<
        DriveHub<hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>>,
        GoogleDriveError,
    > {
        let credentials = self.credentials()?;
        let auth = self.authenticator(&credentials).await?;
        let connector = hyper_rustls::HttpsConnectorBuilder::new()
            .with_native_roots()
            .map_err(|error| GoogleDriveError::Drive(error.to_string()))?
            .https_or_http()
            .enable_http2()
            .build();
        let client = hyper_util::client::legacy::Client::builder(
            hyper_util::rt::TokioExecutor::new(),
        )
        .build(connector);
        Ok(DriveHub::new(client, auth))
    }
}

async fn find_backup_id<C>(hub: &DriveHub<C>) -> Result<Option<String>, GoogleDriveError>
where
    C: hyper_util::client::legacy::connect::Connect + Clone + Send + Sync + 'static,
{
    let (_, listing) = hub
        .files()
        .list()
        .spaces("appDataFolder")
        .q(&format!("name = '{BACKUP_FILE}' and trashed = false"))
        .add_scope(Scope::Appdata)
        .doit()
        .await
        .map_err(|error| GoogleDriveError::Drive(error.to_string()))?;
    Ok(listing
        .files
        .unwrap_or_default()
        .into_iter()
        .find_map(|file| file.id))
}

#[derive(Clone, Copy, Debug)]
struct BrowserDelegate;

impl InstalledFlowDelegate for BrowserDelegate {
    fn present_user_url<'a>(
        &'a self,
        url: &'a str,
        _need_code: bool,
    ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>> {
        Box::pin(async move {
            webbrowser::open(url).map_err(|error| error.to_string())?;
            Ok(String::new())
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::models::{Privilege, RegisteredCommand};

    use super::*;

    #[test]
    fn backup_round_trip_preserves_commands() {
        let mut data = AppData::default();
        let mut command = RegisteredCommand::blank(Privilege::Normal);
        command.name = "List files".into();
        data.commands.push(command);
        let backup = BackupEnvelope::new(data.clone());

        let decoded = BackupEnvelope::decode(&backup.encode().unwrap()).unwrap();

        assert_eq!(decoded.data, data);
    }
}
