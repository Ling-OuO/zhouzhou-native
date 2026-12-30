use std::env;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::error::ConfigurationError;

pub const RAW_DATA_MARKERS: &[&str] = &[
    "settings.json",
    "settings.default.json",
    "library.json",
    "library.log",
    "sessions",
    "frames",
    "README.md",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RawDataLayout {
    pub root: PathBuf,
    pub settings: Option<PathBuf>,
    pub settings_default: Option<PathBuf>,
    pub library: Option<PathBuf>,
    pub library_log: Option<PathBuf>,
    pub sessions_dir: Option<PathBuf>,
    pub archive_dir: Option<PathBuf>,
    pub last_dismissed: Option<PathBuf>,
    pub frames_dir: Option<PathBuf>,
    pub background_images: Vec<PathBuf>,
    pub readme: Option<PathBuf>,
    pub hotkeys_ahk: Option<PathBuf>,
    pub hotkeys_window: Option<PathBuf>,
}

impl RawDataLayout {
    pub fn has_settings(&self) -> bool {
        self.settings.is_some()
    }

    pub fn has_library(&self) -> bool {
        self.library.is_some()
    }

    pub fn has_sessions(&self) -> bool {
        self.sessions_dir.is_some()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RawDataDetector;

impl RawDataDetector {
    pub fn detect(input: impl AsRef<Path>) -> Result<RawDataLayout, ConfigurationError> {
        let input = input.as_ref();
        let metadata = fs::metadata(input)
            .map_err(|_| ConfigurationError::RawDataNotFound(input.to_path_buf()))?;
        if !metadata.is_dir() {
            return Err(ConfigurationError::RawDataNotFound(input.to_path_buf()));
        }

        let candidates = [
            input.to_path_buf(),
            input.join("使用").join("server").join("data"),
            input.join("server").join("data"),
            input.join("data"),
        ];
        let mut checked = Vec::new();
        for candidate in candidates {
            let key = normalized_path_key(&candidate);
            if checked.contains(&key) {
                continue;
            }
            checked.push(key);
            if is_raw_data_root(&candidate) {
                return build_layout(&candidate);
            }
        }

        Err(ConfigurationError::RawDataNotFound(input.to_path_buf()))
    }
}

pub fn detect_raw_data(input: impl AsRef<Path>) -> Result<RawDataLayout, ConfigurationError> {
    RawDataDetector::detect(input)
}

fn is_raw_data_root(path: &Path) -> bool {
    path.is_dir()
        && RAW_DATA_MARKERS
            .iter()
            .any(|marker| path.join(marker).exists())
}

fn build_layout(root: &Path) -> Result<RawDataLayout, ConfigurationError> {
    let root = fs::canonicalize(root).map_err(|source| ConfigurationError::Io {
        action: "canonicalizing",
        path: root.to_path_buf(),
        source,
    })?;
    let root = strip_verbatim_prefix(root);

    let existing = |relative: &str| {
        let path = root.join(relative);
        path.exists().then_some(path)
    };
    let sessions_dir = existing("sessions");
    let archive_dir = existing("sessions/archive");
    let last_dismissed = existing("sessions/.last-dismissed");
    let frames_dir = existing("frames");

    let mut background_images = Vec::new();
    for name in ["bg.jpg", "bg.jpeg", "bg.png", "bg.webp"] {
        if let Some(path) = existing(name) {
            background_images.push(path);
        }
    }

    let hotkeys_dir = root
        .parent()
        .and_then(Path::parent)
        .map(|base| base.join("hotkeys"))
        .filter(|path| path.is_dir())
        .or_else(|| {
            root.parent()
                .map(|parent| parent.join("hotkeys"))
                .filter(|path| path.is_dir())
        });
    let hotkeys_ahk = hotkeys_dir
        .as_ref()
        .map(|dir| dir.join("keys.ahk"))
        .filter(|path| path.exists());
    let hotkeys_window = hotkeys_dir
        .as_ref()
        .map(|dir| dir.join("window.txt"))
        .filter(|path| path.exists());

    Ok(RawDataLayout {
        settings: existing("settings.json"),
        settings_default: existing("settings.default.json"),
        library: existing("library.json"),
        library_log: existing("library.log"),
        sessions_dir,
        archive_dir,
        last_dismissed,
        frames_dir,
        background_images,
        readme: existing("README.md"),
        hotkeys_ahk,
        hotkeys_window,
        root,
    })
}

pub(crate) fn absolute_maybe_missing(path: &Path) -> io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()?.join(path)
    };
    let cleaned = lexical_clean(&absolute);

    let mut cursor = cleaned.clone();
    let mut missing = Vec::new();
    while fs::symlink_metadata(&cursor).is_err() {
        match cursor.file_name() {
            Some(name) => {
                missing.push(name.to_os_string());
                if !cursor.pop() {
                    break;
                }
            }
            None => break,
        }
    }

    let mut base = if cursor.exists() {
        fs::canonicalize(&cursor)?
    } else {
        cursor
    };
    for part in missing.into_iter().rev() {
        base.push(part);
    }
    Ok(strip_verbatim_prefix(base))
}

fn lexical_clean(path: &Path) -> PathBuf {
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            other => output.push(other.as_os_str()),
        }
    }
    output
}

pub(crate) fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

pub(crate) fn normalized_path_key(path: &Path) -> String {
    if cfg!(windows) {
        path.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    } else {
        path.to_string_lossy().trim_end_matches('/').to_string()
    }
}

pub(crate) fn path_is_within(child: &Path, parent: &Path) -> bool {
    let child = normalized_path_key(child);
    let parent = normalized_path_key(parent);
    if child == parent {
        return true;
    }
    let separator = if cfg!(windows) { '\\' } else { '/' };
    child
        .strip_prefix(&parent)
        .is_some_and(|rest| rest.starts_with(separator))
}

#[cfg(test)]
mod tests {
    use super::{path_is_within, RawDataDetector};

    #[test]
    fn path_containment_respects_component_boundaries() {
        let parent = std::path::Path::new(r"C:\Example\data");
        assert!(path_is_within(
            std::path::Path::new(r"C:\Example\data\sessions"),
            parent
        ));
        assert!(path_is_within(
            std::path::Path::new(r"c:\example\DATA"),
            parent
        ));
        assert!(!path_is_within(
            std::path::Path::new(r"C:\Example\data-old"),
            parent
        ));
    }

    #[test]
    fn missing_directory_is_reported() {
        let missing = std::env::temp_dir().join("zhouzhou-configuration-does-not-exist");
        assert!(RawDataDetector::detect(missing).is_err());
    }
}
