use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};

use windows::{
    core::{PCWSTR, PWSTR},
    Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OFN_DONTADDTORECENT, OFN_EXPLORER,
        OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    },
};

use crate::{find_window, wide::to_wide_null, WindowTarget};

/// Must run on the owner window's thread. The modal dialog never changes the app's cwd.
pub fn choose_artwork() -> Result<Option<PathBuf>, String> {
    open_file_dialog(
        "图片 (*.png;*.jpg;*.jpeg;*.webp)\0*.png;*.jpg;*.jpeg;*.webp\0",
        "选择唱片图片",
        "图片选择器无法打开",
    )
}

/// Picks an existing local LRC/text lyric file. Must run on the UI thread.
pub fn choose_lyrics_file() -> Result<Option<PathBuf>, String> {
    open_file_dialog(
        "歌词文件 (*.lrc;*.txt;*.text)\0*.lrc;*.txt;*.text\0所有文件 (*.*)\0*.*\0",
        "选择歌词文件（LRC / 文本）",
        "歌词文件选择器无法打开",
    )
}

fn open_file_dialog(
    filter: &str,
    title_text: &str,
    error_prefix: &str,
) -> Result<Option<PathBuf>, String> {
    let owner = find_window(&WindowTarget::by_process(std::process::id()))
        .map_err(|error| error.to_string())?
        .map(|window| window.hwnd())
        .unwrap_or_default();
    let mut buffer = vec![0u16; 32768];
    let filter = to_wide_null(filter);
    let title = to_wide_null(title_text);
    let mut parameters = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_DONTADDTORECENT
            | OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY,
        ..Default::default()
    };
    // SAFETY: the UTF-16 title, filter and output buffer live through the
    // synchronous call. nMaxFile is the writable capacity in code units.
    if !unsafe { GetOpenFileNameW(&mut parameters) }.as_bool() {
        // SAFETY: immediately reading the error from this thread's common dialog.
        let error = unsafe { CommDlgExtendedError() }.0;
        return if error == 0 {
            Ok(None)
        } else {
            Err(format!("{error_prefix}（{error}）"))
        };
    }
    let length = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    Ok(Some(PathBuf::from(OsString::from_wide(&buffer[..length]))))
}
