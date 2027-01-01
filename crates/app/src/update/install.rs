use std::{
    collections::HashMap,
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
};

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use zip::ZipArchive;

const EXE: &str = "zhouzhou-radio.exe";
const FONTS: &str = "assets/fonts/manifest.json";
const PARENT_PID: &str = "ZHOUZHOU_UPDATE_PARENT_PID";
const MAX_MANIFEST: u64 = 1024 * 1024;
const MAX_PAYLOAD: u64 = 512 * 1024 * 1024;

pub(super) struct Prepared {
    root: PathBuf,
    // Deny writes and deletes until the user chooses to install. Close before TempDir cleanup.
    staged_handles: Vec<File>,
    staging: TempDir,
    files: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    product: String,
    version: String,
    platform: String,
    package_root: String,
    entry_point: String,
    hash_algorithm: String,
    files: Vec<Record>,
}

#[derive(Deserialize)]
struct Record {
    path: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct Font {
    file: String,
}

pub(super) fn prepare(archive: &Path, version: &str) -> Result<Prepared, String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    if exe.file_name() != Some(EXE.as_ref()) {
        return Err(format!("请使用原程序名 {EXE} 进行更新"));
    }
    let root = exe.parent().ok_or("无法确定安装目录")?;
    unpack(archive, version, root).map_err(|e| format!("更新包预检失败：{e}"))
}

fn unpack(archive: &Path, version: &str, root: &Path) -> io::Result<Prepared> {
    let target = Version::parse(version).map_err(io::Error::other)?;
    let current = Version::parse(env!("CARGO_PKG_VERSION")).map_err(io::Error::other)?;
    if !target.cmp_precedence(&current).is_gt() {
        return Err(io::Error::other("更新版本必须高于当前版本"));
    }
    let package = format!("zhouzhou-native-v{version}-windows-x64");
    let prefix = format!("{package}/");
    let mut zip = ZipArchive::new(File::open(archive)?)?;
    if zip.len() > 2048 {
        return Err(io::Error::other("更新包文件数量超限"));
    }
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index)?;
        let name = entry.name();
        if !name.starts_with(&prefix)
            || name.contains(['\\', ':', '\0'])
            || name
                .trim_end_matches('/')
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
            || entry.is_symlink()
        {
            return Err(io::Error::other("更新包包含非法路径或链接"));
        }
    }

    let mut json = Vec::new();
    zip.by_name(&format!("{prefix}manifest.json"))?
        .take(MAX_MANIFEST + 1)
        .read_to_end(&mut json)?;
    if json.len() as u64 > MAX_MANIFEST {
        return Err(io::Error::other("更新清单过大"));
    }
    let manifest: Manifest = serde_json::from_slice(&json)?;
    if manifest.schema_version != 1
        || manifest.product != "Zhouzhou Radio"
        || manifest.version != version
        || manifest.platform != "windows-x64"
        || manifest.package_root != package
        || manifest.entry_point != EXE
        || manifest.hash_algorithm != "SHA256"
    {
        return Err(io::Error::other("更新清单与目标版本或平台不匹配"));
    }
    let mut records = HashMap::new();
    for record in manifest.files {
        if records.insert(record.path.clone(), record).is_some() {
            return Err(io::Error::other("更新清单包含重复文件"));
        }
    }

    // Select by known names. Never use an archive or manifest path as an extraction target.
    let staging = tempfile::Builder::new()
        .prefix(".zhouzhou-update-")
        .tempdir_in(root)?;
    fs::create_dir_all(staging.path().join("assets/fonts"))?;
    let mut staged_handles = Vec::new();
    let mut remaining = MAX_PAYLOAD;
    let mut extract = |name: &str, limit: u64| -> io::Result<()> {
        let record = records
            .remove(name)
            .ok_or_else(|| io::Error::other(format!("清单缺少文件：{name}")))?;
        let mut entry = zip.by_name(&format!("{prefix}{name}"))?;
        if !entry.is_file()
            || record.size == 0
            || record.size > remaining.min(limit)
            || entry.size() != record.size
        {
            return Err(io::Error::other(format!("文件大小异常：{name}")));
        }
        remaining -= record.size;
        const FILE_SHARE_READ: u32 = 1;
        let mut output = File::options()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ)
            .open(staging.path().join(name))?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        let mut size = 0;
        loop {
            let count = entry.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            size += count as u64;
            if size > record.size {
                return Err(io::Error::other("解压数据超限"));
            }
            output.write_all(&buffer[..count])?;
            hasher.update(&buffer[..count]);
        }
        if size != record.size
            || !format!("{:x}", hasher.finalize()).eq_ignore_ascii_case(&record.sha256)
        {
            return Err(io::Error::other(format!("文件校验失败：{name}")));
        }
        output.sync_all()?;
        staged_handles.push(output);
        Ok(())
    };

    extract(EXE, MAX_PAYLOAD)?;
    validate_exe(&staging.path().join(EXE))?;
    extract(FONTS, MAX_MANIFEST)?;
    let fonts: Vec<Font> = serde_json::from_reader(File::open(staging.path().join(FONTS))?)?;
    if fonts.is_empty() {
        return Err(io::Error::other("字体清单为空"));
    }
    let mut files = Vec::new();
    for font in fonts {
        if !valid_font_name(&font.file) {
            return Err(io::Error::other("字体文件名无效"));
        }
        let name = format!("assets/fonts/{}", font.file);
        extract(&name, MAX_PAYLOAD)?;
        files.push(name);
    }
    files.extend([FONTS.to_owned(), EXE.to_owned()]);
    Ok(Prepared {
        root: root.to_owned(),
        staged_handles,
        staging,
        files,
    })
}

fn valid_font_name(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    let device = stem.to_ascii_uppercase();
    !stem.is_empty()
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && matches!(ext, "ttf" | "otf" | "ttc")
        && !matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(device.len() == 4
            && (device.starts_with("COM") || device.starts_with("LPT"))
            && device.as_bytes()[3].is_ascii_digit())
}

fn validate_exe(path: &Path) -> io::Result<()> {
    let mut file = File::open(path)?;
    let mut dos = [0; 64];
    file.read_exact(&mut dos)?;
    let offset = u32::from_le_bytes(dos[60..64].try_into().unwrap());
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut pe = [0; 26];
    file.read_exact(&mut pe)?;
    if &dos[..2] != b"MZ"
        || &pe[..6] != b"PE\0\0\x64\x86"
        || pe[22] & 2 == 0
        || pe[23] & 0x20 != 0
        || pe[24..26] != [0x0b, 0x02]
    {
        return Err(io::Error::other("主程序不是有效的 Windows x64 可执行文件"));
    }
    Ok(())
}

// Reject Windows junctions as well as symlinks before traversing existing directories.
fn exists_as(path: &Path, directory: bool) -> io::Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other(format!(
            "拒绝更新重解析点：{}",
            path.display()
        )));
    }
    if (directory && !metadata.is_dir()) || (!directory && !metadata.is_file()) {
        return Err(io::Error::other(format!(
            "文件类型冲突：{}",
            path.display()
        )));
    }
    Ok(true)
}

impl Prepared {
    pub(super) fn install(self) -> Result<(), String> {
        self.replace_and_launch(|exe| {
            Command::new(exe)
                .args(restart_args(env::args_os().skip(1)))
                .env_remove("ZHOUZHOU_MIGRATE_FROM")
                .env(PARENT_PID, std::process::id().to_string())
                .spawn()?;
            Ok(())
        })
    }

    fn replace_and_launch(
        self,
        launch: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), String> {
        // Serialize commits across preview and normal instances. Windows removes the lock
        // even if this process unexpectedly exits during a rename.
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x04000000;
        let _lock = File::options()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(self.root.join(".zhouzhou-update.lock"))
            .map_err(|e| format!("无法锁定更新目录：{e}"))?;
        let mut backup = tempfile::Builder::new()
            .prefix(".zhouzhou-backup-")
            .tempdir_in(&self.root)
            .map_err(|e| format!("无法创建备份目录：{e}"))?;
        // A panic must never cause TempDir to delete the only copy of an old file.
        backup.disable_cleanup(true);
        drop(self.staged_handles);
        let mut created = Vec::new();
        let mut moves = Vec::new();
        let mut move_file = |from: PathBuf, to: PathBuf| -> io::Result<()> {
            fs::rename(&from, &to)?;
            moves.push((from, to));
            Ok(())
        };
        let result = (|| -> io::Result<()> {
            fs::create_dir_all(backup.path().join("assets/fonts"))?;
            for dir in ["assets", "assets/fonts"] {
                let path = self.root.join(dir);
                if !exists_as(&path, true)? {
                    fs::create_dir(&path)?;
                    created.push(path);
                }
            }
            for name in &self.files {
                let target = self.root.join(name);
                if exists_as(&target, false)? {
                    move_file(target.clone(), backup.path().join(name))?;
                } else if name == EXE {
                    return Err(io::Error::other("找不到原主程序"));
                }
                move_file(self.staging.path().join(name), target)?;
            }
            launch(&self.root.join(EXE))
        })();
        if let Err(error) = result {
            let mut rollback_error = None;
            for (from, to) in moves.into_iter().rev() {
                if let Err(e) = fs::rename(to, from) {
                    rollback_error.get_or_insert(e);
                }
            }
            for dir in created.into_iter().rev() {
                let _ = fs::remove_dir(dir);
            }
            if let Some(e) = rollback_error {
                return Err(format!(
                    "安装失败：{error}，回滚异常：{e}。备份位于 {}",
                    backup.path().display()
                ));
            }
            backup.disable_cleanup(false);
            return Err(format!("安装失败，已恢复原版本：{error}"));
        }
        // The old image is still mapped until this process exits.
        Ok(())
    }
}

fn restart_args(mut args: impl Iterator<Item = OsString>) -> Vec<OsString> {
    let mut result = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--migrate-from" {
            args.next();
            continue;
        }
        let takes_value = arg == "--data-dir" || arg == "--assets-dir" || arg == "--port";
        result.push(arg);
        if takes_value {
            result.extend(args.next());
        }
    }
    result
}

pub(super) fn wait_for_parent() -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    let Ok(value) = env::var(PARENT_PID) else {
        return Ok(());
    };
    env::remove_var(PARENT_PID);
    let pid = value.parse::<u32>().map_err(|_| "更新进程编号无效")?;
    // The child only needs permission to wait. The parent may already have exited.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            return Ok(());
        }
        return Err(format!("无法等待原进程：{error}"));
    }
    let status = unsafe { WaitForSingleObject(handle, 60_000) };
    let error = io::Error::last_os_error();
    unsafe { CloseHandle(handle) };
    match status {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => Err("等待原进程退出超时，请稍后手动启动".into()),
        _ => Err(format!("等待原进程失败：{error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_package_updates_exe_only_layout_and_keeps_backup() -> io::Result<()> {
        use zip::{write::SimpleFileOptions, ZipWriter};

        let root = tempfile::tempdir()?;
        fs::write(root.path().join(EXE), b"old")?;
        fs::write(root.path().join("data.db"), b"user data")?;
        let archive = root.path().join("test.zip");
        let mut writer = ZipWriter::new(File::create(&archive)?);
        let package = "zhouzhou-native-v99.0.0-windows-x64";
        let mut pe = [0u8; 128];
        pe[..2].copy_from_slice(b"MZ");
        pe[60] = 64;
        pe[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        pe[86] = 2;
        pe[88..90].copy_from_slice(&[0x0b, 2]);
        let mut files = Vec::new();
        let payload: [(&str, &[u8]); 4] = [
            (EXE, pe.as_slice()),
            (FONTS, br#"[{"file":"Demo.ttf"}]"#),
            ("assets/fonts/Demo.ttf", b"mock font"),
            ("data.db", b"ignored"),
        ];
        for (name, bytes) in payload {
            writer.start_file(format!("{package}/{name}"), SimpleFileOptions::default())?;
            writer.write_all(bytes)?;
            files.push(serde_json::json!({
                "path": name, "size": bytes.len(), "sha256": format!("{:x}", Sha256::digest(bytes))
            }));
        }
        writer.start_file(
            format!("{package}/manifest.json"),
            SimpleFileOptions::default(),
        )?;
        serde_json::to_writer(
            &mut writer,
            &serde_json::json!({
                "schemaVersion": 1, "product": "Zhouzhou Radio", "version": "99.0.0",
                "platform": "windows-x64", "packageRoot": package, "entryPoint": EXE,
                "hashAlgorithm": "SHA256", "files": files,
            }),
        )?;
        writer.finish()?;

        let update = unpack(&archive, "99.0.0", root.path())?;
        assert_eq!(fs::read(root.path().join(EXE))?, b"old");
        assert!(!root.path().join("assets").exists());
        update
            .replace_and_launch(|exe| {
                assert_eq!(fs::read(exe)?, pe);
                Ok(())
            })
            .unwrap();
        assert_eq!(fs::read(root.path().join("data.db"))?, b"user data");
        assert_eq!(
            fs::read(root.path().join("assets/fonts/Demo.ttf"))?,
            b"mock font"
        );
        let backup = fs::read_dir(root.path())?
            .filter_map(Result::ok)
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".zhouzhou-backup-")
            })
            .expect("backup retained");
        assert_eq!(fs::read(backup.path().join(EXE))?, b"old");
        Ok(())
    }

    #[test]
    fn reject_unsafe_fonts_and_skip_one_time_migration() {
        for name in ["../x.ttf", "x:y.ttf", "NUL.ttf", "a\\b.ttf", "font.exe"] {
            assert!(!valid_font_name(name));
        }
        let args = ["--data-dir", "a b", "--migrate-from", "old", "--no-hotkeys"];
        assert_eq!(
            restart_args(args.into_iter().map(OsString::from)),
            ["--data-dir", "a b", "--no-hotkeys"].map(OsString::from)
        );
    }

    #[test]
    fn launch_failure_restores_old_files_and_removes_new_files() {
        let root = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir_in(root.path()).unwrap();
        for dir in [root.path(), staging.path()] {
            fs::create_dir_all(dir.join("assets/fonts")).unwrap();
        }
        let added = "assets/fonts/new.ttf";
        for name in [EXE, FONTS, "assets/fonts/custom.ttf", "data.db"] {
            fs::write(root.path().join(name), b"old").unwrap();
        }
        for name in [added, FONTS, EXE] {
            fs::write(staging.path().join(name), b"new").unwrap();
        }
        let update = Prepared {
            root: root.path().to_owned(),
            staged_handles: Vec::new(),
            staging,
            files: vec![added.into(), FONTS.into(), EXE.into()],
        };
        let failure = update
            .replace_and_launch(|exe| {
                assert_eq!(fs::read(exe)?, b"new");
                assert_eq!(fs::read(root.path().join(FONTS))?, b"new");
                Err(io::Error::other("simulated spawn failure"))
            })
            .unwrap_err();
        assert!(failure.contains("simulated spawn failure"));
        for name in [EXE, FONTS, "assets/fonts/custom.ttf", "data.db"] {
            assert_eq!(fs::read(root.path().join(name)).unwrap(), b"old");
        }
        assert!(!root.path().join(added).exists());
    }

    #[test]
    fn missing_staged_exe_restores_renamed_binary_and_empty_layout() {
        let root = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir_in(root.path()).unwrap();
        fs::write(root.path().join(EXE), b"old").unwrap();
        let update = Prepared {
            root: root.path().to_owned(),
            staged_handles: Vec::new(),
            staging,
            files: vec![EXE.into()],
        };
        assert!(update
            .replace_and_launch(|_| panic!("unexpected launch"))
            .is_err());
        assert_eq!(fs::read(root.path().join(EXE)).unwrap(), b"old");
        assert!(!root.path().join("assets").exists());
    }
}
