use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ConfigurationError, DataFileKind};
use crate::layout::{
    absolute_maybe_missing, detect_raw_data, normalized_path_key, path_is_within, RawDataLayout,
};
use crate::settings::{empty_library, validate_library};
use crate::sha256::{sha256_file, Sha256};

pub const MIGRATION_MARKER_FILE: &str = ".migration-v1.json";
pub const MIGRATION_MARKER_VERSION: u32 = 1;
pub const BACKUPS_DIRECTORY: &str = "backups";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDigest {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationMarker {
    pub version: u32,
    pub migration_id: String,
    pub source_root: String,
    pub created_at: i64,
    pub created_at_utc: String,
    pub source_fingerprint: String,
    pub backup_path: String,
    pub backup_manifest: String,
    pub files: Vec<FileDigest>,
    pub total_bytes: u64,
    pub generated_files: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub version: u32,
    pub migration_id: String,
    pub source_root: String,
    pub created_at: i64,
    pub created_at_utc: String,
    pub source_fingerprint: String,
    pub files: Vec<FileDigest>,
    pub total_bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrationReport {
    pub migration_id: String,
    pub source_root: PathBuf,
    pub target_root: PathBuf,
    pub backup_dir: PathBuf,
    pub marker_path: PathBuf,
    pub files_copied: usize,
    pub bytes_copied: u64,
    pub sessions_copied: usize,
    pub generated_files: Vec<String>,
    pub source_fingerprint: String,
    pub warnings: Vec<String>,
    pub marker: MigrationMarker,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MigrationOptions {
    pub migration_id: Option<String>,
    pub created_at_ms: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MigrationStatus {
    NotMigrated,
    Migrated(MigrationMarker),
    TargetNotEmpty(PathBuf),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EntryKind {
    Directory,
    File,
}

#[derive(Clone, Debug)]
struct TreeEntry {
    relative: PathBuf,
    kind: EntryKind,
}

pub fn migrate_from_raw(
    raw_dir: impl AsRef<Path>,
    target_dir: impl AsRef<Path>,
) -> Result<MigrationReport, ConfigurationError> {
    migrate_from_raw_with_options(raw_dir, target_dir, &MigrationOptions::default())
}

pub fn migrate_from_raw_with_options(
    raw_dir: impl AsRef<Path>,
    target_dir: impl AsRef<Path>,
    options: &MigrationOptions,
) -> Result<MigrationReport, ConfigurationError> {
    let layout = detect_raw_data(raw_dir)?;
    let target =
        absolute_maybe_missing(target_dir.as_ref()).map_err(|source| ConfigurationError::Io {
            action: "resolving migration target",
            path: target_dir.as_ref().to_path_buf(),
            source,
        })?;

    if path_is_within(&target, &layout.root) {
        return Err(ConfigurationError::TargetInsideSource { target });
    }
    if path_is_within(&layout.root, &target) {
        return Err(ConfigurationError::SourceInsideTarget { raw: layout.root });
    }

    let created_at = resolve_created_at(options)?;
    let migration_id = resolve_migration_id(options, created_at)?;
    let created_at_utc = format_utc(created_at);

    let entries = scan_tree(&layout.root)?;
    let warnings = validate_raw_data(&layout, &entries)?;
    let source_digests = compute_digests(&layout.root, &entries)?;
    let source_fingerprint = fingerprint(&source_digests);
    let total_bytes = source_digests.iter().map(|digest| digest.size).sum();
    let digest_by_path = source_digests
        .iter()
        .map(|digest| (digest.path.clone(), digest.clone()))
        .collect::<BTreeMap<_, _>>();

    inspect_target_before_migration(&target, &layout.root, &source_fingerprint)?;

    let target_parent = target.parent().ok_or_else(|| {
        ConfigurationError::InvalidMigrationOptions(format!(
            "migration target has no parent directory: {}",
            target.display()
        ))
    })?;
    fs::create_dir_all(target_parent).map_err(|source| ConfigurationError::Io {
        action: "creating migration target parent",
        path: target_parent.to_path_buf(),
        source,
    })?;

    let target_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("target");
    let staging_path = target_parent.join(format!(".{target_name}.migrating-{migration_id}"));
    if staging_path.exists() {
        return Err(ConfigurationError::StagingExists(staging_path));
    }
    fs::create_dir(&staging_path).map_err(|source| ConfigurationError::Io {
        action: "creating migration staging directory",
        path: staging_path.clone(),
        source,
    })?;
    let mut staging = StagingGuard::new(staging_path);

    let backup_relative = PathBuf::from(BACKUPS_DIRECTORY).join(&migration_id);
    let backup_raw = backup_relative.join("raw");
    let backup_manifest_relative = backup_relative.join("manifest.json");
    let backup_manifest_path = staging.path().join(&backup_manifest_relative);
    let backup_raw_path = staging.path().join(&backup_raw);

    copy_verified_tree(&layout.root, &backup_raw_path, &entries, &digest_by_path)?;

    copy_verified_tree(&backup_raw_path, staging.path(), &entries, &digest_by_path)?;

    let mut generated_files = Vec::new();
    if layout.library.is_none() {
        let library_path = staging.path().join("library.json");
        let contents = format!("{}\n", serde_json::to_string_pretty(&empty_library())?);
        write_synced_new_file(&library_path, contents.as_bytes())?;
        generated_files.push("library.json".to_string());
    }

    let backup_path_text = to_slash_path(&backup_relative);
    let backup_manifest_text = to_slash_path(&backup_manifest_relative);
    let manifest = BackupManifest {
        version: MIGRATION_MARKER_VERSION,
        migration_id: migration_id.clone(),
        source_root: layout.root.to_string_lossy().into_owned(),
        created_at,
        created_at_utc: created_at_utc.clone(),
        source_fingerprint: source_fingerprint.clone(),
        files: source_digests.clone(),
        total_bytes,
    };
    write_pretty_json(&backup_manifest_path, &manifest)?;

    let marker = MigrationMarker {
        version: MIGRATION_MARKER_VERSION,
        migration_id: migration_id.clone(),
        source_root: layout.root.to_string_lossy().into_owned(),
        created_at,
        created_at_utc,
        source_fingerprint: source_fingerprint.clone(),
        backup_path: backup_path_text,
        backup_manifest: backup_manifest_text,
        files: source_digests.clone(),
        total_bytes,
        generated_files: generated_files.clone(),
    };
    write_pretty_json(&staging.path().join(MIGRATION_MARKER_FILE), &marker)?;

    finalize_staging(&mut staging, &target, &layout.root, &source_fingerprint)?;

    let sessions_copied = entries
        .iter()
        .filter(|entry| entry.kind == EntryKind::File && is_session_log_path(&entry.relative))
        .count();

    Ok(MigrationReport {
        migration_id,
        source_root: layout.root.clone(),
        target_root: target.clone(),
        backup_dir: target.join(BACKUPS_DIRECTORY).join(&marker.migration_id),
        marker_path: target.join(MIGRATION_MARKER_FILE),
        files_copied: source_digests.len(),
        bytes_copied: total_bytes,
        sessions_copied,
        generated_files,
        source_fingerprint,
        warnings,
        marker,
    })
}

pub fn inspect_migration(
    target_dir: impl AsRef<Path>,
) -> Result<MigrationStatus, ConfigurationError> {
    let target =
        absolute_maybe_missing(target_dir.as_ref()).map_err(|source| ConfigurationError::Io {
            action: "resolving migration target",
            path: target_dir.as_ref().to_path_buf(),
            source,
        })?;
    if !target.exists() {
        return Ok(MigrationStatus::NotMigrated);
    }
    if !target.is_dir() {
        return Err(ConfigurationError::TargetNotDirectory(target));
    }
    let marker_path = target.join(MIGRATION_MARKER_FILE);
    if marker_path.exists() {
        return Ok(MigrationStatus::Migrated(read_marker(&marker_path)?));
    }
    if directory_is_empty(&target)? {
        Ok(MigrationStatus::NotMigrated)
    } else {
        Ok(MigrationStatus::TargetNotEmpty(target))
    }
}

pub(crate) fn read_marker(path: &Path) -> Result<MigrationMarker, ConfigurationError> {
    let bytes = fs::read(path).map_err(|source| ConfigurationError::Io {
        action: "reading migration marker",
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_slice(&bytes).map_err(|source| ConfigurationError::InvalidMigrationMarker {
        path: path.to_path_buf(),
        message: source.to_string(),
    })
}

fn inspect_target_before_migration(
    target: &Path,
    raw_root: &Path,
    source_fingerprint: &str,
) -> Result<(), ConfigurationError> {
    if !target.exists() {
        return Ok(());
    }
    if !target.is_dir() {
        return Err(ConfigurationError::TargetNotDirectory(target.to_path_buf()));
    }
    if directory_is_empty(target)? {
        return Ok(());
    }

    let marker_path = target.join(MIGRATION_MARKER_FILE);
    if !marker_path.exists() {
        return Err(ConfigurationError::TargetNotEmpty(target.to_path_buf()));
    }
    let marker = read_marker(&marker_path)?;
    if marker.version != MIGRATION_MARKER_VERSION {
        return Err(ConfigurationError::MigrationMarkerMismatch(
            target.to_path_buf(),
        ));
    }
    if normalized_path_key(Path::new(&marker.source_root)) != normalized_path_key(raw_root) {
        return Err(ConfigurationError::MigrationMarkerMismatch(
            target.to_path_buf(),
        ));
    }
    if marker.source_fingerprint != source_fingerprint {
        return Err(ConfigurationError::SourceChangedSinceMigration(
            raw_root.to_path_buf(),
        ));
    }
    Err(ConfigurationError::AlreadyMigrated(Box::new(marker)))
}

fn resolve_created_at(options: &MigrationOptions) -> Result<i64, ConfigurationError> {
    let value = match options.created_at_ms {
        Some(value) if value < 0 => {
            return Err(ConfigurationError::InvalidMigrationOptions(
                "created_at_ms must not be negative".to_string(),
            ));
        }
        Some(value) => value,
        None => SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
            .unwrap_or(0),
    };
    Ok(value)
}

fn resolve_migration_id(
    options: &MigrationOptions,
    created_at: i64,
) -> Result<String, ConfigurationError> {
    if let Some(id) = &options.migration_id {
        validate_migration_id(id)?;
        return Ok(id.clone());
    }
    let compact = format_utc(created_at).replace(['-', ':', '.'], "");
    Ok(format!("{compact}-{}", std::process::id()))
}

fn validate_migration_id(id: &str) -> Result<(), ConfigurationError> {
    if id.is_empty() || id.len() > 80 {
        return Err(ConfigurationError::InvalidMigrationOptions(
            "migration_id must contain between 1 and 80 characters".to_string(),
        ));
    }
    if !id
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        return Err(ConfigurationError::InvalidMigrationOptions(
            "migration_id may only contain ASCII letters, digits, '-' and '_'".to_string(),
        ));
    }
    Ok(())
}

fn scan_tree(root: &Path) -> Result<Vec<TreeEntry>, ConfigurationError> {
    let mut entries = Vec::new();
    scan_directory(root, root, &mut entries)?;
    entries.sort_by(|left, right| left.relative.cmp(&right.relative));
    Ok(entries)
}

fn scan_directory(
    root: &Path,
    directory: &Path,
    entries: &mut Vec<TreeEntry>,
) -> Result<(), ConfigurationError> {
    let read_dir = fs::read_dir(directory).map_err(|source| ConfigurationError::Io {
        action: "reading raw data directory",
        path: directory.to_path_buf(),
        source,
    })?;
    let mut children = read_dir
        .collect::<Result<Vec<_>, io::Error>>()
        .map_err(|source| ConfigurationError::Io {
            action: "enumerating raw data directory",
            path: directory.to_path_buf(),
            source,
        })?;
    children.sort_by_key(|entry| entry.file_name());

    for child in children {
        let path = child.path();
        let relative = path
            .strip_prefix(root)
            .map_err(|_| ConfigurationError::UnsupportedEntry(path.clone()))?
            .to_path_buf();
        if relative
            .components()
            .next()
            .and_then(|component| component.as_os_str().to_str())
            .is_some_and(|name| {
                name.eq_ignore_ascii_case(BACKUPS_DIRECTORY)
                    || name.eq_ignore_ascii_case(MIGRATION_MARKER_FILE)
            })
        {
            return Err(ConfigurationError::ReservedPath(path));
        }
        let metadata = fs::symlink_metadata(&path).map_err(|source| ConfigurationError::Io {
            action: "inspecting raw data entry",
            path: path.clone(),
            source,
        })?;
        if metadata.file_type().is_symlink() {
            return Err(ConfigurationError::UnsupportedEntry(path));
        }
        if metadata.is_dir() {
            entries.push(TreeEntry {
                relative: relative.clone(),
                kind: EntryKind::Directory,
            });
            scan_directory(root, &path, entries)?;
        } else if metadata.is_file() {
            entries.push(TreeEntry {
                relative,
                kind: EntryKind::File,
            });
        } else {
            return Err(ConfigurationError::UnsupportedEntry(path));
        }
    }
    Ok(())
}

fn compute_digests(
    root: &Path,
    entries: &[TreeEntry],
) -> Result<Vec<FileDigest>, ConfigurationError> {
    let mut digests = Vec::new();
    for entry in entries {
        if entry.kind != EntryKind::File {
            continue;
        }
        let path = root.join(&entry.relative);
        let (size, sha256) = sha256_file(&path).map_err(|source| ConfigurationError::Io {
            action: "hashing raw data file",
            path: path.clone(),
            source,
        })?;
        digests.push(FileDigest {
            path: to_slash_path(&entry.relative),
            size,
            sha256,
        });
    }
    digests.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(digests)
}

fn validate_raw_data(
    layout: &RawDataLayout,
    entries: &[TreeEntry],
) -> Result<Vec<String>, ConfigurationError> {
    let mut warnings = Vec::new();
    let settings_path = layout
        .settings
        .clone()
        .ok_or_else(|| ConfigurationError::MissingSettings(layout.root.join("settings.json")))?;
    ensure_regular_file(&settings_path, DataFileKind::Settings)?;
    validate_json_object_file(&settings_path, DataFileKind::Settings)?;

    if let Some(path) = &layout.settings_default {
        ensure_regular_file(path, DataFileKind::DefaultSettings)?;
        validate_json_object_file(path, DataFileKind::DefaultSettings)?;
    }
    if let Some(path) = &layout.library {
        ensure_regular_file(path, DataFileKind::Library)?;
        let value = read_json_file(path, DataFileKind::Library)?;
        if let Err(message) = validate_library_detailed(&value) {
            return Err(ConfigurationError::InvalidData {
                kind: DataFileKind::Library,
                path: path.clone(),
                line: None,
                message,
            });
        }
    }
    if let Some(path) = &layout.library_log {
        ensure_regular_file(path, DataFileKind::LibraryLog)?;
        validate_library_log(path)?;
    }
    if let Some(path) = &layout.last_dismissed {
        ensure_regular_file(path, DataFileKind::DismissedMarker)?;
        let bytes = fs::read(path).map_err(|source| ConfigurationError::Io {
            action: "reading dismissed-session marker",
            path: path.clone(),
            source,
        })?;
        if std::str::from_utf8(&bytes).is_err() {
            return Err(ConfigurationError::InvalidData {
                kind: DataFileKind::DismissedMarker,
                path: path.clone(),
                line: None,
                message: "file is not valid UTF-8".to_string(),
            });
        }
    }

    for entry in entries {
        if entry.kind != EntryKind::File || !is_session_log_path(&entry.relative) {
            continue;
        }
        let path = layout.root.join(&entry.relative);
        validate_session_log(&path, &mut warnings)?;
    }

    Ok(warnings)
}

fn ensure_regular_file(path: &Path, kind: DataFileKind) -> Result<(), ConfigurationError> {
    let metadata = fs::symlink_metadata(path).map_err(|source| ConfigurationError::Io {
        action: "inspecting",
        path: path.to_path_buf(),
        source,
    })?;
    if metadata.is_file() {
        Ok(())
    } else {
        Err(ConfigurationError::InvalidData {
            kind,
            path: path.to_path_buf(),
            line: None,
            message: "expected a regular file".to_string(),
        })
    }
}

fn validate_json_object_file(path: &Path, kind: DataFileKind) -> Result<Value, ConfigurationError> {
    let value = read_json_file(path, kind)?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(ConfigurationError::InvalidData {
            kind,
            path: path.to_path_buf(),
            line: None,
            message: "top-level JSON value must be an object".to_string(),
        })
    }
}

fn read_json_file(path: &Path, kind: DataFileKind) -> Result<Value, ConfigurationError> {
    let bytes = fs::read(path).map_err(|source| ConfigurationError::Io {
        action: "reading",
        path: path.to_path_buf(),
        source,
    })?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    serde_json::from_slice(bytes).map_err(|source| ConfigurationError::InvalidJson {
        kind,
        path: path.to_path_buf(),
        line: None,
        source,
    })
}

fn validate_library_detailed(value: &Value) -> Result<(), String> {
    validate_library(value).map_err(|_| {
        "library must be an object whose 'songs' member is an array of objects".to_string()
    })?;
    let songs = value["songs"]
        .as_array()
        .expect("validated library always contains songs");
    for (index, song) in songs.iter().enumerate() {
        let object = song
            .as_object()
            .expect("validated library songs are always objects");
        if object.get("id").is_some_and(|value| !value.is_string()) {
            return Err(format!("song at index {index} has a non-string 'id'"));
        }
        if object.get("title").is_some_and(|value| !value.is_string()) {
            return Err(format!("song at index {index} has a non-string 'title'"));
        }
        if let Some(tags) = object.get("tags") {
            let valid = tags
                .as_array()
                .is_some_and(|tags| tags.iter().all(Value::is_string));
            if !valid {
                return Err(format!(
                    "song at index {index} has a non-string-array 'tags'"
                ));
            }
        }
    }
    Ok(())
}

fn validate_library_log(path: &Path) -> Result<(), ConfigurationError> {
    let text = read_utf8_file(path, DataFileKind::LibraryLog)?;
    for (index, raw_line) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let value: Value =
            serde_json::from_str(line).map_err(|source| ConfigurationError::InvalidJson {
                kind: DataFileKind::LibraryLog,
                path: path.to_path_buf(),
                line: Some(line_number),
                source,
            })?;
        let Some(object) = value.as_object() else {
            return Err(ConfigurationError::InvalidData {
                kind: DataFileKind::LibraryLog,
                path: path.to_path_buf(),
                line: Some(line_number),
                message: "each log line must be a JSON object".to_string(),
            });
        };
        if !object.get("t").is_some_and(Value::is_i64) {
            return Err(ConfigurationError::InvalidData {
                kind: DataFileKind::LibraryLog,
                path: path.to_path_buf(),
                line: Some(line_number),
                message: "log entry must contain an integer 't'".to_string(),
            });
        }
        if !object
            .get("op")
            .and_then(Value::as_str)
            .is_some_and(|op| !op.is_empty())
        {
            return Err(ConfigurationError::InvalidData {
                kind: DataFileKind::LibraryLog,
                path: path.to_path_buf(),
                line: Some(line_number),
                message: "log entry must contain a non-empty string 'op'".to_string(),
            });
        }
    }
    Ok(())
}

fn validate_session_log(path: &Path, warnings: &mut Vec<String>) -> Result<(), ConfigurationError> {
    let text = read_utf8_file(path, DataFileKind::SessionLog)?;
    let mut seen_sequences = HashMap::new();
    for (index, raw_line) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let value: Value =
            serde_json::from_str(line).map_err(|source| ConfigurationError::InvalidJson {
                kind: DataFileKind::SessionLog,
                path: path.to_path_buf(),
                line: Some(line_number),
                source,
            })?;
        let Some(object) = value.as_object() else {
            return Err(ConfigurationError::InvalidData {
                kind: DataFileKind::SessionLog,
                path: path.to_path_buf(),
                line: Some(line_number),
                message: "each event line must be a JSON object".to_string(),
            });
        };
        let seq = object
            .get("seq")
            .and_then(Value::as_i64)
            .filter(|seq| *seq >= 1);
        let Some(seq) = seq else {
            return Err(ConfigurationError::InvalidData {
                kind: DataFileKind::SessionLog,
                path: path.to_path_buf(),
                line: Some(line_number),
                message: "event must contain a positive integer 'seq'".to_string(),
            });
        };
        if !object
            .get("t")
            .and_then(Value::as_i64)
            .is_some_and(|timestamp| timestamp >= 0)
        {
            return Err(ConfigurationError::InvalidData {
                kind: DataFileKind::SessionLog,
                path: path.to_path_buf(),
                line: Some(line_number),
                message: "event must contain a non-negative integer 't'".to_string(),
            });
        }
        if !object
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| !kind.is_empty())
        {
            return Err(ConfigurationError::InvalidData {
                kind: DataFileKind::SessionLog,
                path: path.to_path_buf(),
                line: Some(line_number),
                message: "event must contain a non-empty string 'type'".to_string(),
            });
        }
        if object.get("p").is_some_and(|payload| !payload.is_object()) {
            return Err(ConfigurationError::InvalidData {
                kind: DataFileKind::SessionLog,
                path: path.to_path_buf(),
                line: Some(line_number),
                message: "event 'p' member must be an object when present".to_string(),
            });
        }
        if let Some(previous_line) = seen_sequences.insert(seq, line_number) {
            warnings.push(format!(
                "{} has duplicate seq {} on lines {} and {}",
                path.display(),
                seq,
                previous_line,
                line_number
            ));
        }
    }
    Ok(())
}

fn read_utf8_file(path: &Path, kind: DataFileKind) -> Result<String, ConfigurationError> {
    let bytes = fs::read(path).map_err(|source| ConfigurationError::Io {
        action: "reading",
        path: path.to_path_buf(),
        source,
    })?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    String::from_utf8(bytes.to_vec()).map_err(|error| ConfigurationError::InvalidData {
        kind,
        path: path.to_path_buf(),
        line: None,
        message: format!("file is not valid UTF-8: {error}"),
    })
}

fn copy_verified_tree(
    source_root: &Path,
    destination_root: &Path,
    entries: &[TreeEntry],
    digests: &BTreeMap<String, FileDigest>,
) -> Result<(), ConfigurationError> {
    fs::create_dir_all(destination_root).map_err(|source| ConfigurationError::Io {
        action: "creating migration directory",
        path: destination_root.to_path_buf(),
        source,
    })?;
    for entry in entries {
        let destination = destination_root.join(&entry.relative);
        match entry.kind {
            EntryKind::Directory => {
                fs::create_dir_all(&destination).map_err(|source| ConfigurationError::Io {
                    action: "creating migration directory",
                    path: destination,
                    source,
                })?;
            }
            EntryKind::File => {
                let source = source_root.join(&entry.relative);
                let relative_text = to_slash_path(&entry.relative);
                let expected = digests.get(&relative_text).ok_or_else(|| {
                    ConfigurationError::FinalizeMigration {
                        message: format!("missing digest for {relative_text}"),
                    }
                })?;
                let (size, sha256) = copy_file_hashed(&source, &destination)?;
                if size != expected.size || sha256 != expected.sha256 {
                    return Err(ConfigurationError::SourceChangedDuringMigration(source));
                }
            }
        }
    }
    Ok(())
}

fn copy_file_hashed(
    source: &Path,
    destination: &Path,
) -> Result<(u64, String), ConfigurationError> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|source| ConfigurationError::Io {
            action: "creating migration directory",
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let mut input = File::open(source).map_err(|source_error| ConfigurationError::Io {
        action: "opening raw data file",
        path: source.to_path_buf(),
        source: source_error,
    })?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|source_error| ConfigurationError::Io {
            action: "creating migrated file",
            path: destination.to_path_buf(),
            source: source_error,
        })?;

    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|source_error| ConfigurationError::Io {
                action: "reading raw data file",
                path: source.to_path_buf(),
                source: source_error,
            })?;
        if read == 0 {
            break;
        }
        total += read as u64;
        hasher.update(&buffer[..read]);
        output
            .write_all(&buffer[..read])
            .map_err(|source_error| ConfigurationError::Io {
                action: "writing migrated file",
                path: destination.to_path_buf(),
                source: source_error,
            })?;
    }
    output
        .sync_all()
        .map_err(|source_error| ConfigurationError::Io {
            action: "syncing migrated file",
            path: destination.to_path_buf(),
            source: source_error,
        })?;
    Ok((total, hasher.finalize_hex()))
}

fn write_synced_new_file(path: &Path, contents: &[u8]) -> Result<(), ConfigurationError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| ConfigurationError::Io {
            action: "creating migration directory",
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|source| ConfigurationError::Io {
            action: "creating generated migration file",
            path: path.to_path_buf(),
            source,
        })?;
    file.write_all(contents)
        .map_err(|source| ConfigurationError::Io {
            action: "writing generated migration file",
            path: path.to_path_buf(),
            source,
        })?;
    file.sync_all().map_err(|source| ConfigurationError::Io {
        action: "syncing generated migration file",
        path: path.to_path_buf(),
        source,
    })
}

fn write_pretty_json<T: Serialize>(path: &Path, value: &T) -> Result<(), ConfigurationError> {
    let mut contents = serde_json::to_string_pretty(value)?;
    contents.push('\n');
    write_synced_new_file(path, contents.as_bytes())
}

fn finalize_staging(
    staging: &mut StagingGuard,
    target: &Path,
    raw_root: &Path,
    source_fingerprint: &str,
) -> Result<(), ConfigurationError> {
    let target_existed_empty = if target.exists() {
        if !target.is_dir() {
            return Err(ConfigurationError::TargetNotDirectory(target.to_path_buf()));
        }
        if !directory_is_empty(target)? {
            return Err(ConfigurationError::TargetNotEmpty(target.to_path_buf()));
        }
        fs::remove_dir(target).map_err(|source| ConfigurationError::Io {
            action: "removing empty migration target",
            path: target.to_path_buf(),
            source,
        })?;
        true
    } else {
        false
    };

    let staging_path = staging.path().to_path_buf();
    if let Err(source) = fs::rename(&staging_path, target) {
        if target_existed_empty {
            let _ = fs::create_dir(target);
        }
        match inspect_target_before_migration(target, raw_root, source_fingerprint) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        return Err(ConfigurationError::Io {
            action: "finalizing migration directory",
            path: target.to_path_buf(),
            source,
        });
    }
    staging.disarm();
    Ok(())
}

fn directory_is_empty(path: &Path) -> Result<bool, ConfigurationError> {
    let mut entries = fs::read_dir(path).map_err(|source| ConfigurationError::Io {
        action: "reading directory",
        path: path.to_path_buf(),
        source,
    })?;
    match entries.next() {
        None => Ok(true),
        Some(Ok(_)) => Ok(false),
        Some(Err(source)) => Err(ConfigurationError::Io {
            action: "reading directory entry",
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn fingerprint(digests: &[FileDigest]) -> String {
    let mut hasher = Sha256::new();
    for digest in digests {
        hasher.update(digest.path.as_bytes());
        hasher.update(&[0]);
        hasher.update(&digest.size.to_le_bytes());
        hasher.update(digest.sha256.as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize_hex()
}

fn is_session_log_path(relative: &Path) -> bool {
    let mut components = relative.components();
    let first = components.next().and_then(|part| part.as_os_str().to_str());
    if first != Some("sessions") {
        return false;
    }
    relative
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("jsonl"))
}

fn to_slash_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn format_utc(timestamp_ms: i64) -> String {
    let seconds = timestamp_ms.div_euclid(1000);
    let millis = timestamp_ms.rem_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3600;
    let minute = (seconds_of_day % 3600) / 60;
    let second = seconds_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let shifted = days_since_epoch + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

struct StagingGuard {
    path: Option<PathBuf>,
}

impl StagingGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn path(&self) -> &Path {
        self.path
            .as_deref()
            .expect("staging path is available until disarmed")
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::format_utc;

    #[test]
    fn formats_utc_timestamps() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(format_utc(1_700_000_000_123), "2023-11-14T22:13:20.123Z");
        assert_eq!(format_utc(1_798_540_230_400), "2026-12-29T10:30:30.400Z");
    }
}
