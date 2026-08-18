use std::{
    fs::{self, File},
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};

use directories::ProjectDirs;
use tempfile::NamedTempFile;
use thiserror::Error;

use crate::models::AppData;

const DATA_FILE: &str = "commands.json";

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("could not determine the application data directory")]
    NoDataDirectory,
    #[error("stored data uses unsupported schema version {0}")]
    UnsupportedSchema(u32),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid data file: {0}")]
    Json(#[from] serde_json::Error),
    #[error("could not replace data file: {0}")]
    Persist(#[from] tempfile::PersistError),
}

#[derive(Clone, Debug)]
pub struct AppStore {
    path: PathBuf,
}

impl AppStore {
    pub fn discover() -> Result<Self, StorageError> {
        let dirs = ProjectDirs::from("dev", "CommandRegister", "CommandRegister")
            .ok_or(StorageError::NoDataDirectory)?;
        Ok(Self::at(dirs.data_local_dir().join(DATA_FILE)))
    }

    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<AppData, StorageError> {
        if !self.path.exists() {
            return Ok(AppData::default());
        }

        let data: AppData = serde_json::from_reader(BufReader::new(File::open(&self.path)?))?;
        if data.schema_version > AppData::default().schema_version {
            return Err(StorageError::UnsupportedSchema(data.schema_version));
        }
        Ok(data)
    }

    pub fn save(&self, data: &AppData) -> Result<(), StorageError> {
        let parent = self.path.parent().ok_or(StorageError::NoDataDirectory)?;
        fs::create_dir_all(parent)?;

        let mut temp = NamedTempFile::new_in(parent)?;
        {
            let mut writer = BufWriter::new(temp.as_file_mut());
            serde_json::to_writer_pretty(&mut writer, data)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
        temp.as_file().sync_all()?;

        #[cfg(windows)]
        if self.path.exists() {
            fs::remove_file(&self.path)?;
        }

        temp.persist(&self.path)?;
        sync_parent(parent)?;
        Ok(())
    }
}

fn sync_parent(parent: &Path) -> Result<(), std::io::Error> {
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Privilege, RegisteredCommand};

    #[test]
    fn saves_and_loads_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let store = AppStore::at(dir.path().join("nested").join(DATA_FILE));
        let mut expected = AppData::default();
        expected
            .commands
            .push(RegisteredCommand::blank(Privilege::Normal));

        store.save(&expected).unwrap();

        assert_eq!(store.load().unwrap(), expected);
    }
}
