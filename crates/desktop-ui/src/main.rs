#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{process::ExitCode, sync::Arc};

use serde_json::{json, Map, Value};
use tokio::sync::Mutex;
use zhouzhou_application::CoreRuntime;
use zhouzhou_desktop_ui::{
    run_console, unix_time_ms, ConsoleBackend, ConsoleBridge, ConsoleCommand,
};
use zhouzhou_domain::{Badge, DanmakuInput, Song, SongLibrary};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn print_help() {
    println!(
        "舟粥电台原生控制台 {VERSION}\n\
\n\
用法: zhouzhou-desktop [选项]\n\
\n\
  --demo       启动带示例数据的本地桌面控制台（默认）\n\
  --smoke      无窗口自检桥接层和示例状态后退出\n\
  --version    显示版本\n\
  --help       显示帮助\n\
\n\
此程序不启动 HTTP 服务；完整应用由主程序注入业务桥后运行。"
    );
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("zhouzhou-desktop: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    if arguments
        .iter()
        .any(|argument| matches!(argument.as_str(), "--help" | "-h"))
    {
        print_help();
        return Ok(());
    }
    if arguments
        .iter()
        .any(|argument| matches!(argument.as_str(), "--version" | "-V"))
    {
        println!("zhouzhou-desktop {VERSION}");
        return Ok(());
    }
    let smoke = arguments.iter().any(|argument| argument == "--smoke");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| format!("无法创建本地运行时：{error}"))?;
    let backend = Arc::new(demo_backend(runtime.handle().clone())?);

    if smoke {
        let snapshot = backend
            .snapshot(unix_time_ms())
            .map_err(|error| error.diagnostic_text())?;
        let receipt = backend
            .dispatch(
                ConsoleCommand::AddSong("自检曲目".to_string()),
                unix_time_ms(),
            )
            .map_err(|error| error.diagnostic_text())?;
        let after = backend
            .snapshot(unix_time_ms())
            .map_err(|error| error.diagnostic_text())?;
        if after.queue_count != snapshot.queue_count + 1 {
            return Err("自检失败：队列数量未按预期增加".to_string());
        }
        println!(
            "desktop-ui smoke ok: status={}, queue={}→{}, action={}",
            snapshot.status_label, snapshot.queue_count, after.queue_count, receipt.message
        );
        return Ok(());
    }

    run_console(backend).map_err(|error| error.to_string())?;
    drop(runtime);
    Ok(())
}

fn demo_backend(handle: tokio::runtime::Handle) -> Result<ConsoleBackend, String> {
    let now = unix_time_ms() - 90_000;
    let settings = json!({
        "anchor": {"roomId": "728800"},
        "autoApproveLevel": 5,
        "style": {},
        "hotkeys": {
            "startNext": "F1", "break": "F2", "draw": "F3", "undo": "F4",
            "resingOrSkip": "F5", "approve": "F6", "reject": "F7", "toggleHidden": "F9"
        }
    });
    let library = SongLibrary {
        songs: vec![
            demo_song(
                "demo-1",
                "晴天",
                &["流行", "校园"],
                ["周杰伦", "周杰伦", "周杰伦"],
                "前奏响起",
                269,
            ),
            demo_song(
                "demo-2",
                "青花瓷",
                &["流行", "古风"],
                ["周杰伦", "方文山", "周杰伦"],
                "古筝前奏",
                239,
            ),
            demo_song(
                "demo-3",
                "夜曲",
                &["流行", "说唱"],
                ["周杰伦", "方文山", "周杰伦"],
                "钢琴前奏",
                226,
            ),
            demo_song(
                "demo-4",
                "兰亭序",
                &["古风", "抒情"],
                ["周杰伦", "方文山", "周杰伦"],
                "书法画面",
                253,
            ),
        ],
        extra: Map::new(),
    };
    let mut runtime = CoreRuntime::fresh(settings, library, now);
    let _ = runtime.perform_action("startStream", json!({}), now + 1);
    let _ = runtime.perform_action("addSong", json!({"value": "晴天"}), now + 2);
    let _ = runtime.perform_action("addSong", json!({"value": "青花瓷"}), now + 3);
    let _ = runtime.perform_action("addBlindbox", json!({"value": "流行"}), now + 4);
    let _ = runtime.perform_action("F1", json!({}), now + 5);
    let mut messages = Vec::new();
    let mut events = Vec::new();
    for (offset, nick, level, text) in [
        (30_000, "小舟", Some(3.0), "点一首《夜曲》"),
        (55_000, "阿晴", None, "排一首 流行 盲盒"),
        (85_000, "晚风", None, "今天的晴天好好听！"),
    ] {
        let at = now + offset;
        let input = DanmakuInput {
            nick: Some(nick.to_string()),
            badge: level.map(|level| Badge {
                name: "舟粥团".to_string(),
                level,
            }),
            text: text.to_string(),
            ts: Some(at),
            source: "dyhub".to_string(),
            room_id: Some(json!("728800")),
        };
        let result = runtime.ingest_danmaku(&input.source, &input, at)?;
        let stored = &result["events"][0];
        let payload = &stored["p"];
        let request_id = payload["requestId"].as_str().unwrap_or_default();
        let (label, rule, action) = match result["decision"].as_str() {
            Some("pending") => ("待审核点歌", "需要主播审核", "进入待处理，等待主播审核"),
            Some("auto") => ("自动点歌", "自动通过规则命中", "已自动进入队列"),
            Some("ignored") => ("弹幕", "未命中点歌命令", "保留为普通弹幕"),
            _ => ("点歌判断", "点歌规则已判断", "已拦截"),
        };
        let recognition = match payload["kind"].as_str() {
            Some("song") => format!("歌曲 · {}", payload["value"].as_str().unwrap_or_default()),
            Some("blindbox") => format!("盲盒 · {}", payload["value"].as_str().unwrap_or_default()),
            _ => "普通弹幕".to_string(),
        };
        let message = format!("{nick}：{text}");
        messages.push(json!({"at": at, "text": message}));
        events.push(json!({
            "at": at,
            "eventId": stored["seq"].as_i64().map(|seq| seq.to_string()).unwrap_or_default(),
            "kind": if result["decision"] == "ignored" { "chat" } else { "song_request" },
            "label": label,
            "text": message,
            "rawText": text,
            "source": input.source,
            "roomId": input.room_id,
            "nick": nick,
            "requestId": request_id,
            "itemId": if request_id.is_empty() { String::new() } else { format!("request_{request_id}") },
            "recognition": recognition,
            "ruleHit": rule,
            "finalAction": action,
            "decision": result["decision"]
        }));
    }
    let last = messages.last().ok_or("缺少演示弹幕")?;
    let last_at = last["at"].as_i64().ok_or("缺少演示弹幕时间")?;
    runtime.set_danmaku_status(
        json!({
            "label": "演示模式",
            "detail": "本地示例数据，未连接真实直播间",
            "roomId": "728800",
            "received": messages.len(),
            "lastMessage": last["text"],
            "lastAt": last_at,
            "recentMessages": messages,
            "recentEvents": events
        }),
        last_at,
    );
    Ok(ConsoleBackend::new(Arc::new(Mutex::new(runtime)), handle))
}

fn demo_song(
    id: &str,
    title: &str,
    tags: &[&str],
    [artist, lyricist, composer]: [&str; 3],
    cue: &str,
    duration_sec: u64,
) -> Song {
    let mut extra = Map::new();
    extra.insert("durationSec".to_string(), json!(duration_sec));
    extra.insert("artist".to_string(), Value::String(artist.to_string()));
    extra.insert("lyricist".to_string(), Value::String(lyricist.to_string()));
    extra.insert("composer".to_string(), Value::String(composer.to_string()));
    extra.insert("cue".to_string(), Value::String(cue.to_string()));
    Song {
        id: id.to_string(),
        title: title.to_string(),
        tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
        extra,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Clipboard, Key, Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent,
    };
    use slint::{ComponentHandle, Model, PhysicalSize, SharedString};
    use std::{path::Path, rc::Rc};
    use zhouzhou_desktop_ui::ConsoleApp;

    #[derive(Default)]
    struct OffscreenPlatform {
        clipboard: std::cell::RefCell<String>,
    }

    impl Platform for OffscreenPlatform {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
        }

        fn set_clipboard_text(&self, text: &str, _: Clipboard) {
            self.clipboard.replace(text.to_owned());
        }

        fn clipboard_text(&self, _: Clipboard) -> Option<String> {
            Some(self.clipboard.borrow().clone())
        }
    }

    fn offscreen_console(
    ) -> Result<(tokio::runtime::Runtime, ConsoleApp), Box<dyn std::error::Error>> {
        slint::platform::set_platform(Box::<OffscreenPlatform>::default()).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        static SET_ASSETS: std::sync::Once = std::sync::Once::new();
        SET_ASSETS.call_once(|| {
            zhouzhou_domain::set_overlay_assets_dir(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
            )
            .unwrap();
        });
        let backend = demo_backend(runtime.handle().clone())?;
        let app = ConsoleApp::new(Arc::new(backend))?;
        app.show()?;
        Ok((runtime, app))
    }

    #[test]
    fn queue_keyboard_and_input_limits() -> Result<(), Box<dyn std::error::Error>> {
        let (_runtime, app) = offscreen_console()?;
        let ui = app.window();
        ui.window().set_size(PhysicalSize::new(980, 610));
        let count = ui.get_queue_count();
        assert_eq!(
            ui.invoke_preview_danmaku("点歌：《晴天》".into()),
            "歌曲 · 晴天"
        );
        assert_eq!(
            ui.invoke_preview_danmaku("排一首 古风盲盒".into()),
            "盲盒 · 古风"
        );
        assert_eq!(ui.invoke_preview_danmaku("今天很好听".into()), "普通弹幕");
        assert_eq!(ui.get_queue_count(), count);
        let press = |text: SharedString| {
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
            slint::platform::update_timers_and_animations();
        };
        let focus_search = || {
            ui.window().dispatch_event(WindowEvent::KeyPressed {
                text: Key::Control.into(),
            });
            press("k".into());
            ui.window().dispatch_event(WindowEvent::KeyReleased {
                text: Key::Control.into(),
            });
        };
        for tab in [0, 2] {
            ui.set_tab(tab);
            ui.window().take_snapshot()?;
            focus_search();
            press("周".into());
            assert_eq!(ui.get_song_entry(), "周");
            press(Key::DownArrow.into());
            press(Key::DownArrow.into());
            press(Key::Return.into());
            // The offscreen platform has no event loop to deliver the bridge's change callback.
            app.refresh();
            assert_eq!(ui.get_song_entry(), "");
            assert_eq!(ui.get_queue_model().iter().last().unwrap().title, "青花瓷");
            let count = ui.get_queue_count();
            press("临".into());
            press(Key::Escape.into());
            assert_eq!(ui.get_song_entry(), "");
            press(" ".into());
            press(Key::Return.into());
            app.refresh();
            assert_eq!(ui.get_queue_count(), count);
            press(Key::Escape.into());
        }
        let waiting = ui.get_queue_model().row_data(1).unwrap();
        ui.set_rename_queue_title(waiting.title.clone());
        ui.set_rename_queue_id(waiting.id);
        ui.window().take_snapshot()?;
        press("改".into());
        assert_eq!(ui.get_rename_queue_title(), "改");
        press(Key::Escape.into());
        assert_eq!(ui.get_rename_queue_id(), "");
        ui.window().take_snapshot()?;
        focus_search();
        press("临".into());
        assert_eq!(ui.get_song_entry(), "临");
        press(Key::Escape.into());
        let count = ui.get_queue_count();
        ui.set_song_entry("舟".repeat(21).into());
        press(Key::Return.into());
        app.refresh();
        assert_eq!(ui.get_queue_count(), count);
        assert_eq!(ui.get_song_entry().as_str(), "舟".repeat(21));
        ui.set_song_entry("舟".repeat(20).into());
        press(Key::Return.into());
        app.refresh();
        assert_eq!(ui.get_queue_count(), count + 1);
        assert_eq!(ui.get_song_entry(), "");
        ui.on_add_song_requested(|_| false);
        press("留".into());
        press(Key::Return.into());
        assert_eq!(ui.get_song_entry(), "留");
        ui.hide()?;
        Ok(())
    }

    #[test]
    #[ignore = "生成桌面控制台各尺寸的验收截图"]
    fn design_snapshots() -> Result<(), Box<dyn std::error::Error>> {
        let (_runtime, app) = offscreen_console()?;
        let ui = app.window();
        let output = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/design");
        std::fs::create_dir_all(&output)?;

        for (width, height) in [(980, 610), (1280, 720), (1920, 1080)] {
            ui.window().set_size(PhysicalSize::new(width, height));
            for tab in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13] {
                ui.set_tab(tab);
                // 只有导播台展示待审核、弹幕和画面预览三个侧栏页。
                let dock_count = if tab == 0 { 3 } else { 1 };
                for dock in 0..dock_count {
                    ui.set_dock_tab(if tab == 9 { 1 } else { dock });
                    slint::platform::update_timers_and_animations();
                    let snapshot = ui.window().take_snapshot()?;
                    let path =
                        output.join(format!("{width}x{height}-tab-{tab:02}-dock-{dock}.png"));
                    assert_eq!(
                        (snapshot.width(), snapshot.height()),
                        (width, height),
                        "{path:?}"
                    );
                    image::save_buffer(
                        &path,
                        snapshot.as_bytes(),
                        width,
                        height,
                        image::ColorType::Rgba8,
                    )?;
                    println!("{}", path.display());
                }
            }
        }
        ui.set_tab(0);
        ui.set_dock_tab(0);
        ui.window().set_size(PhysicalSize::new(980, 610));
        let capture = |name: &str| -> Result<(), Box<dyn std::error::Error>> {
            slint::platform::update_timers_and_animations();
            let snapshot = ui.window().take_snapshot()?;
            image::save_buffer(
                output.join(format!("{name}.png")),
                snapshot.as_bytes(),
                snapshot.width(),
                snapshot.height(),
                image::ColorType::Rgba8,
            )?;
            Ok(())
        };
        // Hit the actual title regions in the minimum-size software window.
        // Only the isolated platform's in-memory clipboard receives the text.
        let click = |x, y| {
            let position = slint::LogicalPosition::new(x, y);
            let button = PointerEventButton::Left;
            ui.window()
                .dispatch_event(WindowEvent::PointerMoved { position });
            ui.window()
                .dispatch_event(WindowEvent::PointerPressed { position, button });
            ui.window()
                .dispatch_event(WindowEvent::PointerReleased { position, button });
            slint::platform::update_timers_and_animations();
        };
        let copied = || {
            slint::private_unstable_api::ensure_context()
                .unwrap()
                .platform()
                .clipboard_text(Clipboard::DefaultClipboard)
                .unwrap()
        };
        ui.window().take_snapshot()?;
        click(283., 88.);
        assert_eq!(copied(), "晴天");
        click(281., 348.);
        assert_eq!(copied(), "青花瓷");
        click(739., 137.);
        assert_eq!(copied(), "夜曲");
        let before_copy = ui.get_queue_count();
        ui.set_notice("".into());
        ui.set_song_entry("周".into());
        capture("queue-search")?;
        click(220., 362.);
        assert_eq!(copied(), "晴天");
        app.refresh();
        assert_eq!(ui.get_song_entry(), "周");
        assert_eq!(ui.get_queue_count(), before_copy);
        capture("song-copied")?;
        ui.set_notice("".into());
        ui.set_song_entry("歌".repeat(21).into());
        capture("song-too-long")?;
        ui.set_song_entry("".into());
        ui.set_tab(3);
        ui.window().take_snapshot()?;
        click(226., 249.);
        assert_eq!(copied(), "青花瓷");
        assert_eq!(ui.get_library_dialog(), "");
        ui.set_tab(12);
        ui.window().take_snapshot()?;
        click(283., 213.);
        assert_eq!(copied(), "夜曲");
        click(283., 300.);
        assert_eq!(copied(), "夜曲", "unopened box tags are not song names");
        ui.set_tab(1);
        ui.window().take_snapshot()?;
        click(226., 332.);
        assert_eq!(copied(), "晴天");
        ui.set_tab(0);
        ui.window().take_snapshot()?;
        click(772., 327.);
        app.refresh();
        assert_eq!(ui.get_pending_count(), 1);
        assert_eq!(ui.get_pending_model().row_data(0).unwrap().title, "夜曲");
        assert!(ui.get_queue_model().iter().last().unwrap().blindbox);
        ui.invoke_undo_requested(ui.get_undo_token());
        app.refresh();
        assert_eq!(ui.get_queue_count(), before_copy);
        assert_eq!(ui.get_pending_count(), 2);
        ui.set_requests_only(true);
        assert_eq!(ui.get_danmaku_event_model().row_count(), 2);
        ui.set_requests_only(false);
        assert_eq!(ui.get_danmaku_event_model().row_count(), 3);
        for status in [
            "pending",
            "accepted",
            "playing",
            "completed",
            "failed",
            "skipped",
        ] {
            ui.set_workflow_filter(status.into());
            assert_eq!(
                ui.get_workflow_model().row_count(),
                ui.get_all_workflow()
                    .iter()
                    .filter(|r| r.status_key == status)
                    .count()
            );
        }
        ui.set_library_tag("古风".into());
        assert_eq!(ui.get_library_model().row_count(), 2);
        ui.set_library_query("青花".into());
        assert_eq!(ui.get_library_model().row_count(), 1);
        let hotkey = |key: &str| {
            ui.invoke_hotkey_requested(key.into());
            app.refresh();
        };
        hotkey("F2");
        assert!(ui.get_is_break());
        assert!(ui.get_undo_token().is_empty());
        capture("paused")?;
        hotkey("F2");
        assert!(ui.get_is_singing());
        hotkey("F6");
        assert_eq!(ui.get_pending_count(), 1);
        hotkey("F5");
        assert_eq!(ui.get_sung_count(), 0);
        assert_eq!(ui.get_current_title(), "青花瓷");
        assert!(!ui.get_is_singing());
        assert_eq!(ui.get_song_text(), "00:00");
        assert_eq!(ui.get_undo_label(), "撤销跳过");
        ui.invoke_undo_requested(ui.get_undo_token());
        app.refresh();
        assert_eq!(ui.get_current_title(), "晴天");
        hotkey("F1");
        assert_eq!(ui.get_sung_count(), 1);
        assert_eq!(ui.get_sung_model().row_data(0).unwrap().song_id, "demo-1");
        assert_eq!(ui.get_current_title(), "青花瓷");
        assert!(!ui.get_is_singing());
        assert_eq!(ui.get_song_text(), "00:00");
        assert_eq!(ui.get_workflow_playing_count(), 0);
        ui.window().set_size(PhysicalSize::new(1280, 720));
        ui.set_notice("".into());
        capture("after-cut")?;
        ui.set_queue_section(2);
        capture("queue-sung")?;
        click(300., 384.);
        assert_eq!(copied(), "晴天");
        ui.set_queue_section(0);
        hotkey("F1");
        assert!(ui.get_is_singing());
        assert_eq!(ui.get_current_title(), "青花瓷");
        ui.set_tab(12);
        ui.invoke_reject_requested(ui.get_pending_model().row_data(0).unwrap().request_id);
        app.refresh();
        assert_eq!(ui.get_pending_count(), 0);
        ui.set_notice("".into());
        capture("review-empty")?;
        ui.set_tab(0);
        hotkey("F1");
        assert!(ui.get_current_blindbox() && !ui.get_current_drawn());
        capture("blindbox")?;
        hotkey("F3");
        assert!(ui.get_current_drawn());
        let held_id = ui.get_current_id();
        ui.invoke_suspend_queue_requested(held_id.clone());
        app.refresh();
        ui.set_queue_section(1);
        assert_eq!(ui.get_suspended_model().row_count(), 1);
        capture("queue-suspended")?;
        click(253., 414.);
        assert_eq!(
            copied(),
            ui.get_suspended_model().row_data(0).unwrap().title.as_str()
        );
        ui.invoke_resume_queue_requested(held_id);
        app.refresh();
        assert_eq!(ui.get_suspended_model().row_count(), 0);
        ui.invoke_clear_requested();
        app.refresh();
        assert_eq!(ui.get_queue_count(), 0);
        ui.set_notice("".into());
        capture("queue-empty")?;
        // The title is elided at minimum width. Both click targets must copy all 20 characters.
        let full_title = "晴天之后还有很多想与你一起走过的春夏秋冬";
        assert!(ui.invoke_add_song_requested(full_title.into()));
        app.refresh();
        ui.set_queue_section(0);
        ui.window().set_size(PhysicalSize::new(980, 610));
        ui.window().take_snapshot()?;
        click(283., 88.);
        assert_eq!(copied(), full_title);
        assert!(ui.get_notice().contains("已复制歌名"));
        ui.set_notice("".into());
        click(281., 348.);
        assert_eq!(copied(), full_title);
        assert!(ui.get_notice().contains("已复制歌名"));
        assert_eq!(ui.get_queue_count(), 1);
        capture("song-copied-long")?;
        ui.invoke_switches_requested(false, false);
        app.refresh();
        assert!(!ui.get_accepting() && !ui.get_setting_review_enabled());
        // Exercise plain zero counters in both nested rows and the taller selected row.
        ui.window().set_size(PhysicalSize::new(1280, 720));
        ui.set_tab(3);
        ui.set_notice("".into());
        ui.set_queue_model(Default::default());
        ui.set_all_library(Default::default());
        ui.set_library_tag("".into());
        ui.set_library_query("".into());
        ui.set_library_count(0);
        ui.set_danmaku_event_count(4);
        capture("sidebar-counters")?;
        ui.set_tab(8);
        ui.set_update_phase("available".into());
        ui.set_update_message("发现新版本".into());
        ui.set_update_version("0.1.5".into());
        capture("update-available")?;
        ui.set_update_phase("disabled".into());
        ui.set_tab(0);
        for title in [
            "春日来信",
            "山海之间",
            "森林小径",
            "晚风",
            "薄荷糖",
            "纸飞机",
            "风铃",
        ] {
            assert!(ui.invoke_add_song_requested(title.into()));
        }
        app.refresh();
        hotkey("F1");
        ui.set_notice("".into());
        assert_eq!(ui.get_queue_count(), 8);
        ui.invoke_request_result(
            "failed".into(),
            "小舟".into(),
            "晚霞".into(),
            "主播已停止点歌".into(),
            0,
        );
        slint::platform::update_timers_and_animations();
        ui.window().take_snapshot()?;
        std::thread::sleep(std::time::Duration::from_millis(290));
        capture("request-stopped")?;
        ui.invoke_switches_requested(true, false);
        app.refresh();
        assert!(ui.get_accepting());
        ui.set_dock_tab(2);
        ui.invoke_request_result(
            "success".into(),
            "小舟".into(),
            "风铃".into(),
            "点歌成功".into(),
            7,
        );
        capture("request-success")?;
        ui.hide()?;
        Ok(())
    }
}
