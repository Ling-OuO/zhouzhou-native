#![cfg_attr(not(windows), allow(unused))]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bootstrap;
mod host;
mod persistence;
mod update;

#[cfg(not(windows))]
compile_error!("zhouzhou-native only targets Windows 10/11 x86_64");

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    time::Duration,
};

use axum::Router;
use serde_json::Value;
use tokio::sync::{mpsc, watch, Mutex};
use zhouzhou_application::{CoreRuntime, SystemRandom};
use zhouzhou_desktop_ui::{ComponentHandle, ConsoleApp, ConsoleBackend, ConsoleConfig};
use zhouzhou_event_store::EventStore;
use zhouzhou_overlay_server::{build_router, now_ms, HostActions, ServerContext};
use zhouzhou_platform_windows::{
    activate_existing_window, enable_per_monitor_v2, Hotkey, HotkeyEvent, HotkeyManager,
    SingleInstance, WindowTarget,
};

use crate::{
    bootstrap::{bootstrap, BootstrapOptions},
    host::NativeHost,
    persistence::{database_path, SqlitePersistence},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const APP_ID: &str = "zhouzhou-radio-native";
const CONSOLE_TITLE: &str = "舟粥电台 · 原生控制台";
const PREVIEW_TITLE: &str = "舟粥电台 · 原生控制台 · 叠层预览";
const DEFAULT_PORT: u16 = 8787;

struct Cli {
    data_dir: PathBuf,
    assets_dir: PathBuf,
    port: u16,
    migrate_from: Option<PathBuf>,
    headless: bool,
    open_editor: bool,
    editor_preview: bool,
    no_hotkeys: bool,
}

fn print_help() {
    println!(
        "舟粥电台 Windows 原生版 {VERSION}\n\
\n\
用法: zhouzhou-radio [选项]\n\
\n\
  --data-dir <目录>        指定数据目录（默认 %LOCALAPPDATA%\\ZhouzhouRadio）\n\
  --assets-dir <目录>      指定静态素材目录\n\
  --port <端口>            本地控制服务端口（默认 8787，仅监听 127.0.0.1）\n\
  --migrate-from <目录>    从原版 server/data 只读迁移配置、曲库、会话与布局\n\
  --headless               不启动桌面窗口（用于诊断或自动化）\n\
  --open-editor            打开原生控制台并进入叠层编辑页\n\
  --editor-preview         独立预览窗口，须指定非默认目录和端口，不注册全局快捷键\n\
  --no-hotkeys             不注册全局快捷键\n\
  --version                显示版本\n\
  --help                   显示帮助"
    );
}

fn default_data_dir() -> PathBuf {
    if let Ok(path) = std::env::var("ZHOUZHOU_DATA_DIR") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return PathBuf::from(local).join("ZhouzhouRadio");
        }
    }
    PathBuf::from("data")
}

fn parse_cli() -> Result<Option<Cli>, String> {
    let mut args = std::env::args().skip(1);
    let mut data_dir = default_data_dir();
    let mut assets_dir = zhouzhou_domain::default_assets_dir();
    let mut port = std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_PORT);
    let mut migrate_from = std::env::var("ZHOUZHOU_MIGRATE_FROM")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from);
    let mut headless = false;
    let mut open_editor = false;
    let mut editor_preview = false;
    let mut no_hotkeys = false;
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--help" | "-h" => {
                print_help();
                return Ok(None);
            }
            "--version" | "-V" => {
                println!("zhouzhou-radio {VERSION}");
                return Ok(None);
            }
            "--headless" => headless = true,
            "--open-editor" => open_editor = true,
            "--editor-preview" => editor_preview = true,
            "--no-hotkeys" => no_hotkeys = true,
            "--data-dir" => {
                data_dir = PathBuf::from(
                    args.next()
                        .ok_or_else(|| "--data-dir requires a path".to_string())?,
                );
            }
            "--assets-dir" => {
                assets_dir = PathBuf::from(
                    args.next()
                        .ok_or_else(|| "--assets-dir requires a path".to_string())?,
                );
            }
            "--migrate-from" => {
                migrate_from =
                    Some(PathBuf::from(args.next().ok_or_else(|| {
                        "--migrate-from requires a path".to_string()
                    })?));
            }
            "--port" => {
                port = args
                    .next()
                    .ok_or_else(|| "--port requires a number".to_string())?
                    .parse()
                    .map_err(|_| "--port must be a number from 1 to 65535".to_string())?;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if port == 0 {
        return Err("--port must not be 0".to_string());
    }
    if editor_preview {
        if headless
            || data_dir == default_data_dir()
            || port == DEFAULT_PORT
            || migrate_from.is_some()
        {
            return Err("独立预览需要不同的 --data-dir 和 --port，不能同时迁移或无界面运行".into());
        }
        no_hotkeys = true;
        open_editor = true;
    }
    Ok(Some(Cli {
        data_dir,
        assets_dir,
        port,
        migrate_from,
        headless,
        open_editor,
        editor_preview,
        no_hotkeys,
    }))
}

fn log_line(data_dir: &Path, message: &str) {
    let timestamp = now_ms();
    println!("[{timestamp}] {message}");
    let _ = std::fs::create_dir_all(data_dir);
    let log_path = data_dir.join("app.log");
    let line = format!("{timestamp} {message}\n");
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

fn log_hotkey_errors(data_dir: &Path, errors: &[String]) {
    if errors.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(data_dir);
    let line = format!("{}\n", errors.join("\n"));
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir.join("hotkey-errors.log"))
    {
        let _ = file.write_all(line.as_bytes());
    }
    for error in errors {
        eprintln!("全局快捷键注册失败: {error}");
    }
}

fn parse_hotkey(value: &str) -> Option<Hotkey> {
    let upper = value.trim().to_ascii_uppercase();
    let number = upper.strip_prefix('F')?.parse::<u8>().ok()?;
    Hotkey::function_key(number)
}

fn spawn_hotkeys(
    runtime: Arc<Mutex<CoreRuntime>>,
    handle: tokio::runtime::Handle,
    data_dir: PathBuf,
    shutdown: watch::Receiver<()>,
    warnings: watch::Sender<String>,
    mut recording: watch::Receiver<bool>,
    feedback: mpsc::UnboundedSender<(String, bool)>,
) -> Result<std::thread::Thread, String> {
    std::thread::Builder::new()
        .name("zhouzhou-hotkeys".to_string())
        .spawn(move || {
            let mut manager = HotkeyManager::new();
            let mut actions = std::collections::HashMap::<i32, String>::new();
            let backend = ConsoleBackend::new(runtime.clone(), handle.clone());
            let mut last_configuration = Vec::new();
            let mut changes = handle.block_on(async { runtime.lock().await.changes() });
            loop {
                if shutdown.has_changed().unwrap_or(true) {
                    break;
                }
                // Even a complete recording cycle between polls invalidates queued keys.
                if recording.has_changed().unwrap_or(false) {
                    recording.borrow_and_update();
                    let errors = manager.unregister_all();
                    if !errors.is_empty() {
                        log_line(&data_dir, &format!("hotkey unregister failed: {errors:?}"));
                    }
                    actions.clear();
                    last_configuration.clear();
                    let _ = manager.pump_thread_events();
                }
                if *recording.borrow() {
                    std::thread::park_timeout(Duration::from_millis(20));
                    continue;
                }
                if last_configuration.is_empty() || changes.has_changed().unwrap_or(false) {
                    changes.borrow_and_update();
                    let configured = handle
                        .block_on(async { configured_hotkeys(runtime.lock().await.settings()) });
                    if configured != last_configuration {
                        let _ = manager.unregister_all();
                        let _ = manager.pump_thread_events();
                        actions.clear();
                        let mut errors = Vec::new();
                        let mut failed = Vec::new();
                        for (action, value) in &configured {
                            let Some(hotkey) = parse_hotkey(value) else {
                                failed.push(value.clone());
                                errors.push(format!("{action}: unsupported hotkey {value:?}"));
                                continue;
                            };
                            match manager.register(hotkey) {
                                Ok(id) => {
                                    actions.insert(id.raw(), action.clone());
                                }
                                Err(error) => {
                                    failed.push(value.clone());
                                    errors.push(format!("{action} ({value}): {error}"));
                                }
                            }
                        }
                        log_hotkey_errors(&data_dir, &errors);
                        warnings.send_replace(if failed.is_empty() {
                            String::new()
                        } else {
                            format!(
                                "无法注册 {}，请检查键位或其他应用是否占用。仍可使用控制台按钮。",
                                failed.join("、")
                            )
                        });
                        last_configuration = configured;
                    }
                }
                for HotkeyEvent { id, .. } in manager.pump_thread_events() {
                    if recording.has_changed().unwrap_or(false) {
                        break;
                    }
                    let Some(action) = actions.get(&id.raw()) else {
                        continue;
                    };
                    let result = match backend.dispatch_hotkey_at(action, now_ms()) {
                        Ok(receipt) => (receipt.message, false),
                        Err(error) => {
                            log_line(
                                &data_dir,
                                &format!("hotkey action {action} failed: {error}"),
                            );
                            (error.message, true)
                        }
                    };
                    let _ = feedback.send(result);
                }
                std::thread::park_timeout(Duration::from_millis(20));
            }
        })
        .map(|worker| worker.thread().clone())
        .map_err(|error| format!("无法创建快捷键线程: {error}"))
}

fn configured_hotkeys(settings: &Value) -> Vec<(String, String)> {
    [
        ("startNext", "F1"),
        ("break", "F2"),
        ("draw", "F3"),
        ("undo", "F4"),
        ("resingOrSkip", "F5"),
        ("approve", "F6"),
        ("reject", "F7"),
        ("toggleHidden", "F9"),
    ]
    .into_iter()
    .map(|(key, action)| {
        // ConsoleBackend maps logical F1/F5/F9 to consoleNext/consoleSkip/toggleHidden.
        let value = settings
            .pointer(&format!("/hotkeys/{key}"))
            .and_then(Value::as_str)
            .unwrap_or(action);
        (action.to_string(), value.to_ascii_uppercase())
    })
    .collect()
}

async fn acquire_single_instance(preview: bool) -> Result<Option<SingleInstance>, String> {
    let (app_id, title) = if preview {
        ("zhouzhou-radio-editor-preview", PREVIEW_TITLE)
    } else {
        (APP_ID, CONSOLE_TITLE)
    };
    let target = WindowTarget::by_title(title);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(instance) = SingleInstance::try_acquire(app_id).map_err(|e| e.to_string())? {
            return Ok(Some(instance));
        }
        if zhouzhou_platform_windows::TrayIcon::request_show(title)
            || activate_existing_window(&target)
                .map_err(|e| e.to_string())?
                .is_some()
        {
            return Ok(None);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("舟粥电台已在运行，但未找到可激活的控制台窗口".to_string());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn run() -> Result<(), String> {
    let Some(cli) = parse_cli()? else {
        return Ok(());
    };
    zhouzhou_domain::set_overlay_assets_dir(&cli.assets_dir)?;
    #[cfg(windows)]
    {
        let _ = enable_per_monitor_v2();
    }
    let _instance = if cli.headless {
        None
    } else {
        let Some(instance) = acquire_single_instance(cli.editor_preview).await? else {
            return Ok(());
        };
        Some(instance)
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", cli.port))
        .await
        .map_err(|error| format!("无法监听 127.0.0.1:{}：{error}", cli.port))?;
    std::fs::create_dir_all(&cli.data_dir).map_err(|error| error.to_string())?;
    let directory = cli
        .data_dir
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if cli.editor_preview
        && default_data_dir()
            .canonicalize()
            .is_ok_and(|default| default == directory)
    {
        return Err("预览目录不能指向正式数据目录".into());
    }
    let _data_guard = lock_data_directory(&directory)?;
    let now = now_ms();
    let bootstrapped = bootstrap(
        &cli.data_dir,
        BootstrapOptions {
            raw_data: cli.migrate_from.clone(),
            now,
        },
    )
    .map_err(|error| error.to_string())?;

    let store = Arc::new(
        EventStore::open(database_path(&cli.data_dir)).map_err(|error| error.to_string())?,
    );
    let mut persistence = SqlitePersistence::new(
        store.clone(),
        &cli.data_dir,
        bootstrapped.session_id.clone(),
    )?;
    persistence.set_current_session(bootstrapped.session_id.clone());
    let last_bounds = bootstrapped.settings.pointer("/layout/bounds").cloned();
    let runtime = Arc::new(Mutex::new(CoreRuntime::from_parts(
        bootstrapped.settings,
        bootstrapped.defaults,
        bootstrapped.library,
        bootstrapped.events,
        bootstrapped.session_id,
        bootstrapped.last,
        Box::new(SystemRandom),
        Some(Box::new(persistence)),
    )));
    let (shutdown_tx, shutdown_rx) = watch::channel(());
    let overlay_url = format!("http://127.0.0.1:{}/overlay", cli.port);
    let lyrics_api_url = format!("http://127.0.0.1:{}", cli.port);
    let lyrics_url = format!("http://127.0.0.1:{}/lyrics-overlay", cli.port);
    let host = Arc::new(NativeHost::from_runtime(
        tokio::runtime::Handle::current(),
        runtime.clone(),
        overlay_url.clone(),
    ));
    host.start_native_listener();
    let host_for_context: Arc<dyn zhouzhou_overlay_server::HostActions> = host.clone();
    let context = ServerContext::new(
        runtime.clone(),
        cli.assets_dir.clone(),
        cli.data_dir.clone(),
    )
    .with_host(host_for_context)
    .with_shutdown(shutdown_tx.clone())
    .with_last_bounds(last_bounds);
    let router: Router = build_router(context);
    log_line(
        &cli.data_dir,
        &format!(
            "舟粥电台 {VERSION} 已启动：http://127.0.0.1:{}/dock  （叠层 /overlay）",
            cli.port
        ),
    );
    if let Some(message) = bootstrapped.migration_message {
        log_line(&cli.data_dir, &format!("数据迁移: {message}"));
    }
    if bootstrapped.imported_files > 0 {
        log_line(
            &cli.data_dir,
            &format!("检测到 {} 个原版会话文件", bootstrapped.imported_files),
        );
    }
    let (warning_tx, warning_rx) = watch::channel(String::new());
    let (recording_tx, recording_rx) = watch::channel(false);
    let (feedback_tx, mut feedback_rx) = mpsc::unbounded_channel();
    let hotkey_worker = if cli.no_hotkeys {
        None
    } else {
        match spawn_hotkeys(
            runtime.clone(),
            tokio::runtime::Handle::current(),
            cli.data_dir.clone(),
            shutdown_rx.clone(),
            warning_tx.clone(),
            recording_rx,
            feedback_tx,
        ) {
            Ok(worker) => Some(worker),
            Err(error) => {
                log_line(&cli.data_dir, &error);
                warning_tx.send_replace(error);
                None
            }
        }
    };
    if !cli.editor_preview {
        let auto_runtime = runtime.clone();
        let auto_host = Arc::clone(&host);
        let mut auto_shutdown = shutdown_rx.clone();
        let auto_data_dir = cli.data_dir.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = auto_shutdown.changed() => break,
                    _ = tokio::time::sleep(Duration::from_secs(10)) => {
                        let dyhub = auto_host.dyhub_status();
                        let mut runtime = auto_runtime.lock().await;
                        if let Err(error) = runtime.auto_start(Some(&dyhub), now_ms()) {
                            log_line(&auto_data_dir, &format!("自动开播检查失败: {error}"));
                        }
                    }
                }
            }
        });
    }
    let mut shutdown_rx_server = shutdown_rx.clone();
    if cli.headless {
        drop(feedback_rx);
    } else {
        let ui_runtime = runtime.clone();
        let ui_handle = tokio::runtime::Handle::current();
        let ui_shutdown = shutdown_tx.clone();
        let ui_host = Arc::clone(&host);
        let data_dir = cli.data_dir.clone();
        let frame_dir = cli.data_dir.join("frames");
        let export_dir = cli.data_dir.join("exports");
        std::thread::Builder::new()
            .name("zhouzhou-desktop-ui".to_string())
            .spawn(move || {
                let config = ConsoleConfig {
                    editor_url: format!("{overlay_url}?edit=1"),
                    preview_url: overlay_url,
                    lyrics_url,
                    lyrics_api_url: lyrics_api_url.clone(),
                    ..ConsoleConfig::default()
                };
                let bridge = Arc::new(
                    ConsoleBackend::new(ui_runtime, ui_handle.clone())
                        .with_reconnect(Arc::new(move || ui_host.reconnect_native_listener()))
                        .with_data_dir(data_dir)
                        .with_host_warning(warning_rx)
                        .with_artwork(frame_dir, zhouzhou_platform_windows::choose_artwork)
                        .with_lyrics(
                            lyrics_api_url,
                            zhouzhou_platform_windows::choose_lyrics_file,
                        )
                        .with_export_dir(export_dir)
                        .with_config(config)
                        .expect("local preview URL"),
                );
                match ConsoleApp::new(bridge) {
                    Ok(app) => {
                        app.window().set_hotkeys_disabled(cli.no_hotkeys);
                        if let Some(worker) = hotkey_worker {
                            app.window().on_recording_changed(move |active| {
                                recording_tx.send_replace(active);
                                worker.unpark();
                            });
                            let window = app.window().as_weak();
                            ui_handle.spawn(async move {
                                while let Some((message, is_error)) = feedback_rx.recv().await {
                                    let posted = window.upgrade_in_event_loop(move |ui| {
                                        ui.invoke_feedback(message.into(), is_error);
                                    });
                                    if posted.is_err() {
                                        break;
                                    }
                                }
                            });
                        }
                        if cli.editor_preview {
                            app.window().set_window_title(PREVIEW_TITLE.into());
                        } else {
                            update::bind(app.window(), ui_handle);
                        }
                        if cli.open_editor {
                            app.window().set_tab(7);
                        }
                        if let Err(error) = app.run() {
                            eprintln!("桌面窗口退出失败: {error}");
                        }
                    }
                    Err(error) => eprintln!("桌面窗口启动失败: {error}"),
                }
                // Drop the shell icon before the server finishes shutting down.
                let _ = ui_shutdown.send(());
            })
            .map_err(|error| format!("无法创建桌面窗口线程: {error}"))?;
    }
    let server = axum::serve(listener, router).with_graceful_shutdown(async move {
        tokio::select! {
            _ = shutdown_rx_server.changed() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
    });
    server.await.map_err(|error| error.to_string())?;
    host.shutdown().await;
    let _ = shutdown_tx.send(());
    let _ = std::fs::remove_file(cli.data_dir.join(".running"));
    let _ = store.checkpoint();
    log_line(&cli.data_dir, "舟粥电台已正常退出");
    Ok(())
}

fn lock_data_directory(directory: &Path) -> Result<SingleInstance, String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    directory.to_string_lossy().to_lowercase().hash(&mut hasher);
    let key = format!("{APP_ID}.data.{:016x}", hasher.finish());
    SingleInstance::try_acquire(&key)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "数据目录正在使用，请关闭已有实例或选择其他目录".into())
}

fn main() -> ExitCode {
    if let Err(error) = update::wait_for_parent() {
        eprintln!("更新后启动失败: {error}");
        return ExitCode::FAILURE;
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("无法初始化异步运行时: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("启动失败: {error}");
            ExitCode::FAILURE
        }
    }
}
