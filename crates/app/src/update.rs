mod github;
mod install;

use std::cell::Cell;

use tokio::{runtime::Handle, task::JoinHandle};
use zhouzhou_desktop_ui::{ComponentHandle, ConsoleWindow, ExternalUrlOpener, SystemUrlOpener};

const RELEASE_URL: &str = "https://github.com/Ling-OuO/zhouzhou-native/releases/latest";

pub(super) fn wait_for_parent() -> Result<(), String> {
    install::wait_for_parent()
}

pub(super) fn bind(ui: &ConsoleWindow, runtime: Handle) {
    let weak = ui.as_weak();
    let opener = runtime.clone();
    ui.on_open_release(move || {
        let weak = weak.clone();
        opener.spawn_blocking(move || {
            if let Err(error) = SystemUrlOpener.open(RELEASE_URL) {
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.invoke_feedback(error.message.into(), true);
                });
            }
        });
    });

    let weak = ui.as_weak();
    ui.on_check_update(move || {
        let Some(ui) = weak.upgrade() else { return };
        if !matches!(
            ui.get_update_phase().as_str(),
            "idle" | "latest" | "available" | "error"
        ) {
            return;
        }
        ui.set_update_version("".into());
        ui.set_update_progress(0);
        status(&ui, "checking", "正在检查更新…");
        finish_on_ui(&ui, &runtime, runtime.spawn(github::check()), checked);
    });

    ui.set_update_phase("idle".into());
    ui.invoke_check_update();
}

fn status(ui: &ConsoleWindow, phase: &str, message: &str) {
    ui.set_update_message(message.into());
    ui.set_update_phase(phase.into());
}

// All phase transitions run on the UI thread. Only a successful task enables
// the next action, including quitting after the installer starts the new binary.
fn finish_on_ui<T: Send + 'static>(
    ui: &ConsoleWindow,
    runtime: &Handle,
    task: JoinHandle<Result<T, String>>,
    success: impl FnOnce(&ConsoleWindow, T, Handle) + Send + 'static,
) {
    let weak = ui.as_weak();
    let handle = runtime.clone();
    runtime.spawn(async move {
        let result = task
            .await
            .unwrap_or_else(|error| Err(format!("更新任务中断：{error}")));
        let _ = weak.upgrade_in_event_loop(move |ui| match result {
            Ok(value) => success(&ui, value, handle),
            Err(error) => {
                ui.set_update_progress(0);
                status(&ui, "error", &error);
            }
        });
    });
}

fn checked(ui: &ConsoleWindow, release: Option<github::Release>, runtime: Handle) {
    let Some(release) = release else {
        status(ui, "latest", "暂无更高版本");
        return;
    };
    ui.set_update_version(release.version.as_str().into());
    status(ui, "available", "发现新版本");

    let weak = ui.as_weak();
    ui.on_download_update(move || {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_update_phase() != "available" {
            return;
        }
        status(&ui, "downloading", "正在下载更新…");
        let progress_ui = ui.as_weak();
        let task = runtime.spawn(download_and_prepare(release.clone(), move |percent| {
            let _ = progress_ui.upgrade_in_event_loop(move |ui| {
                let percent = i32::from(percent.min(100));
                if ui.get_update_phase() == "downloading" && percent > ui.get_update_progress() {
                    ui.set_update_progress(percent);
                    if percent == 100 {
                        ui.set_update_message("正在校验并解压更新…".into());
                    }
                }
            });
        }));
        finish_on_ui(&ui, &runtime, task, ready);
    });
}

async fn download_and_prepare(
    release: github::Release,
    progress: impl Fn(u8) + Send + Sync,
) -> Result<install::Prepared, String> {
    let directory =
        tempfile::tempdir().map_err(|error| format!("无法创建更新临时目录：{error}"))?;
    let archive = directory.path().join("update.zip");
    github::download(&release, &archive, progress).await?;
    tokio::task::spawn_blocking(move || {
        let result = install::prepare(&archive, &release.version);
        drop(directory);
        result
    })
    .await
    .map_err(|error| format!("解压更新任务中断：{error}"))?
}

fn ready(ui: &ConsoleWindow, prepared: install::Prepared, runtime: Handle) {
    ui.set_update_progress(100);
    status(
        ui,
        "ready",
        &format!("v{} 已通过校验，等待安装", ui.get_update_version()),
    );
    let prepared = Cell::new(Some(prepared));
    let weak = ui.as_weak();
    ui.on_install_update(move || {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_update_phase() != "ready" {
            return;
        }
        if ui.get_is_live() {
            ui.invoke_feedback("正在直播，请结束直播后再重启更新".into(), true);
            return;
        }
        ui.invoke_save_settings_requested();
        if ui.get_live_dirty() || ui.get_rules_dirty() || ui.get_keys_dirty() {
            ui.set_update_message("设置保存失败，请修正后再重启更新".into());
            return;
        }

        let Some(prepared) = prepared.take() else {
            return;
        };
        status(&ui, "installing", "正在安装并启动新版本…");
        let task = runtime.spawn_blocking(move || prepared.install());
        finish_on_ui(&ui, &runtime, task, |ui, (), _| ui.invoke_quit_requested());
    });
}
