use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::db::storage_guard;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexerSettings {
    #[serde(default)]
    pub render_cloud_stl_in_ram: bool,
}

/// The directory is the initialized app-local data directory, never a catalog source.
pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    pub fn new(app_local_data_dir: &Path) -> Self {
        Self {
            path: app_local_data_dir.join("config.json"),
        }
    }

    pub fn load(&self) -> IndexerSettings {
        storage_guard::check_app_file(&self.path)
            .and_then(|()| fs::read(&self.path))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, settings: IndexerSettings) -> Result<(), ConfigWriteError> {
        storage_guard::check_app_file(&self.path)?;
        let directory = self
            .path
            .parent()
            .ok_or(io::ErrorKind::InvalidInput)
            .map_err(io::Error::from)?;
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(temp.as_file_mut(), &settings).map_err(io::Error::from)?;
        temp.as_file().sync_all()?;
        storage_guard::check_app_file(&self.path)?;
        temp.persist(&self.path).map_err(|error| error.error)?;
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
#[error("Impossibile salvare le impostazioni. Controlla la cartella dati dell’app e riprova.")]
pub struct ConfigWriteError(#[from] io::Error);
