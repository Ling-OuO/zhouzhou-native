use std::mem::size_of;

use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

use crate::error::PlatformError;
use crate::handle::OwnedHandle;
use crate::wide::from_wide_nul;

/// Executable names recognized as OBS Studio on Windows.
pub const OBS_EXECUTABLE_NAMES: [&str; 2] = ["obs64.exe", "obs32.exe"];

/// Read-only information about a detected OBS process.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObsProcessInfo {
    pub process_id: u32,
    pub parent_process_id: u32,
    pub thread_count: u32,
    pub executable_name: String,
}

/// Whether `name` is a recognized OBS executable basename.
pub fn is_obs_executable_name(name: &str) -> bool {
    let basename = name.rsplit(['\\', '/']).next().unwrap_or(name);
    OBS_EXECUTABLE_NAMES
        .iter()
        .any(|candidate| basename.eq_ignore_ascii_case(candidate))
}

/// Enumerate OBS processes without opening, signaling, or terminating them.
pub fn detect_obs_processes() -> Result<Vec<ObsProcessInfo>, PlatformError> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|error| PlatformError::from_windows_error("CreateToolhelp32Snapshot", error))?;
    let snapshot = OwnedHandle::new(snapshot);

    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..PROCESSENTRY32W::default()
    };
    unsafe {
        Process32FirstW(snapshot.raw(), &mut entry)
            .map_err(|error| PlatformError::from_windows_error("Process32FirstW", error))?;
    }

    let mut processes = Vec::new();
    loop {
        let executable_name = from_wide_nul(&entry.szExeFile);
        if is_obs_executable_name(&executable_name) {
            processes.push(ObsProcessInfo {
                process_id: entry.th32ProcessID,
                parent_process_id: entry.th32ParentProcessID,
                thread_count: entry.cntThreads,
                executable_name,
            });
        }

        let next = unsafe { Process32NextW(snapshot.raw(), &mut entry) };
        if next.is_err() {
            break;
        }
    }
    Ok(processes)
}

/// Whether at least one OBS process is currently present.
pub fn is_obs_running() -> Result<bool, PlatformError> {
    Ok(!detect_obs_processes()?.is_empty())
}

#[cfg(test)]
mod tests {
    use super::is_obs_executable_name;

    #[test]
    fn obs_name_matching_is_case_insensitive_and_exact() {
        assert!(is_obs_executable_name("obs64.exe"));
        assert!(is_obs_executable_name(
            r"C:\Program Files\obs-studio\bin\64bit\OBS64.EXE"
        ));
        assert!(is_obs_executable_name("obs32.exe"));
        assert!(!is_obs_executable_name("obs64.exe.bak"));
        assert!(!is_obs_executable_name("myobs64.exe"));
        assert!(!is_obs_executable_name(""));
    }
}
