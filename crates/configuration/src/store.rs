use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use crate::error::{ConfigurationError, DataFileKind};
use crate::layout::strip_verbatim_prefix;
use crate::migration::{
    inspect_migration, migrate_from_raw, migrate_from_raw_with_options, MigrationMarker,
    MigrationOptions, MigrationReport, MigrationStatus,
};
use crate::settings::{empty_library, validate_library, AppConfig, SettingsDocument};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigurationStore {
    root: PathBuf,
}

impl ConfigurationStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn open(root: impl Into<PathBuf>) -> Result<Self, ConfigurationError> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(|source| ConfigurationError::Io {
            action: "creating configuration directory",
            path: root.clone(),
            source,
        })?;
        let root = fs::canonicalize(&root).map_err(|source| ConfigurationError::Io {
            action: "canonicalizing configuration directory",
            path: root,
            source,
        })?;
        Ok(Self {
            root: strip_verbatim_prefix(root),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn settings_path(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    pub fn default_settings_path(&self) -> PathBuf {
        self.root.join("settings.default.json")
    }

    pub fn library_path(&self) -> PathBuf {
        self.root.join("library.json")
    }

    pub fn migrate_from_raw(
        &self,
        raw_dir: impl AsRef<Path>,
    ) -> Result<MigrationReport, ConfigurationError> {
        migrate_from_raw(raw_dir, &self.root)
    }

    pub fn migrate_from_raw_with_options(
        &self,
        raw_dir: impl AsRef<Path>,
        options: &MigrationOptions,
    ) -> Result<MigrationReport, ConfigurationError> {
        migrate_from_raw_with_options(raw_dir, &self.root, options)
    }

    pub fn migration_status(&self) -> Result<MigrationStatus, ConfigurationError> {
        inspect_migration(&self.root)
    }

    pub fn migration_marker(&self) -> Result<Option<MigrationMarker>, ConfigurationError> {
        match self.migration_status()? {
            MigrationStatus::NotMigrated => Ok(None),
            MigrationStatus::Migrated(marker) => Ok(Some(marker)),
            MigrationStatus::TargetNotEmpty(path) => Err(ConfigurationError::TargetNotEmpty(path)),
        }
    }

    pub fn load_settings(&self) -> Result<SettingsDocument, ConfigurationError> {
        let path = self.settings_path();
        if !path.exists() {
            return Err(ConfigurationError::MissingSettings(path));
        }
        load_settings_file(&path, DataFileKind::Settings)
    }

    pub fn load_default_settings(&self) -> Result<Option<SettingsDocument>, ConfigurationError> {
        let path = self.default_settings_path();
        if !path.exists() {
            return Ok(None);
        }
        load_settings_file(&path, DataFileKind::DefaultSettings).map(Some)
    }

    pub fn load_optional_library(&self) -> Result<Option<Value>, ConfigurationError> {
        let path = self.library_path();
        if !path.exists() {
            return Ok(None);
        }
        load_library_file(&path).map(Some)
    }

    pub fn load_library(&self) -> Result<Value, ConfigurationError> {
        Ok(self.load_optional_library()?.unwrap_or_else(empty_library))
    }

    pub fn load_app_config(&self) -> Result<AppConfig, ConfigurationError> {
        let settings = self.load_settings()?;
        let default_settings = self.load_default_settings()?;
        let library = self.load_library()?;
        AppConfig::new(settings, default_settings, library)
    }

    pub fn save_settings(&self, settings: &SettingsDocument) -> Result<(), ConfigurationError> {
        let mut contents = settings.to_pretty_json()?;
        contents.push('\n');
        atomic_write(&self.settings_path(), contents.as_bytes())
    }

    pub fn save_library(&self, library: &Value) -> Result<(), ConfigurationError> {
        validate_library(library)?;
        let mut contents = serde_json::to_string_pretty(library)?;
        contents.push('\n');
        atomic_write(&self.library_path(), contents.as_bytes())
    }
}

fn load_settings_file(
    path: &Path,
    kind: DataFileKind,
) -> Result<SettingsDocument, ConfigurationError> {
    let bytes = fs::read(path).map_err(|source| ConfigurationError::Io {
        action: "reading settings file",
        path: path.to_path_buf(),
        source,
    })?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let value: Value =
        serde_json::from_slice(bytes).map_err(|source| ConfigurationError::InvalidJson {
            kind,
            path: path.to_path_buf(),
            line: None,
            source,
        })?;
    SettingsDocument::from_value(value).map_err(|_| ConfigurationError::InvalidData {
        kind,
        path: path.to_path_buf(),
        line: None,
        message: "top-level JSON value must be an object".to_string(),
    })
}

fn load_library_file(path: &Path) -> Result<Value, ConfigurationError> {
    let bytes = fs::read(path).map_err(|source| ConfigurationError::Io {
        action: "reading library file",
        path: path.to_path_buf(),
        source,
    })?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let value: Value =
        serde_json::from_slice(bytes).map_err(|source| ConfigurationError::InvalidJson {
            kind: DataFileKind::Library,
            path: path.to_path_buf(),
            line: None,
            source,
        })?;
    validate_library(&value).map_err(|_| ConfigurationError::InvalidData {
        kind: DataFileKind::Library,
        path: path.to_path_buf(),
        line: None,
        message: "library must be an object whose 'songs' member is an array of objects"
            .to_string(),
    })?;
    Ok(value)
}

fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), ConfigurationError> {
    let parent = path.parent().ok_or_else(|| ConfigurationError::Io {
        action: "resolving parent of",
        path: path.to_path_buf(),
        source: std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "target path has no parent directory",
        ),
    })?;
    fs::create_dir_all(parent).map_err(|source| ConfigurationError::Io {
        action: "creating configuration directory",
        path: parent.to_path_buf(),
        source,
    })?;

    let temp = unique_sibling(path, "tmp");
    let write_result = (|| -> Result<(), ConfigurationError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|source| ConfigurationError::Io {
                action: "creating temporary configuration file",
                path: temp.clone(),
                source,
            })?;
        file.write_all(contents)
            .map_err(|source| ConfigurationError::Io {
                action: "writing temporary configuration file",
                path: temp.clone(),
                source,
            })?;
        file.sync_all().map_err(|source| ConfigurationError::Io {
            action: "syncing temporary configuration file",
            path: temp.clone(),
            source,
        })?;
        replace_file(&temp, path)
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_result
}

fn replace_file(temp: &Path, destination: &Path) -> Result<(), ConfigurationError> {
    match fs::rename(temp, destination) {
        Ok(()) => return Ok(()),
        Err(first_error) if !destination.exists() => {
            return Err(ConfigurationError::Io {
                action: "replacing configuration file",
                path: destination.to_path_buf(),
                source: first_error,
            });
        }
        Err(_) => {}
    }

    let backup = unique_sibling(destination, "bak");
    fs::rename(destination, &backup).map_err(|source| ConfigurationError::Io {
        action: "preserving previous configuration file",
        path: destination.to_path_buf(),
        source,
    })?;
    match fs::rename(temp, destination) {
        Ok(()) => {
            let _ = fs::remove_file(backup);
            Ok(())
        }
        Err(source) => {
            let _ = fs::rename(&backup, destination);
            Err(ConfigurationError::Io {
                action: "replacing configuration file",
                path: destination.to_path_buf(),
                source,
            })
        }
    }
}

fn unique_sibling(path: &Path, suffix: &str) -> PathBuf {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("configuration");
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(
        ".{file_name}.{suffix}-{}-{counter}",
        std::process::id()
    ))
}
