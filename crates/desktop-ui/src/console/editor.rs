//! Local draft of the OBS layout. Only Save publishes it to the running overlay.
use super::{
    generated::{OverlayDraft, SceneRect, Sticker},
    refresh_window, set_notice, ConsoleWindow,
};
use crate::{
    backend::{parse_integer, parse_range, unix_time_ms},
    model::OverlaySnapshot,
    style::style_pack,
    ConsoleBridge, ConsoleCommand, ConsoleError, ConsoleSnapshot,
};
use serde_json::{json, Value};
use slint::{Color, ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::Arc,
};

const PREVIEW_WIDTH: u32 = 540;
const PREVIEW_HEIGHT: u32 = 960;
const PREVIEW_MAX_FPS: i64 = 30;

fn signature(layout: &Value) -> String {
    let mut content = layout.clone();
    // Computed by the live browser source, not editable and not a competing draft.
    if let Some(value) = content.as_object_mut() {
        value.remove("bounds");
    }
    content.to_string()
}

fn color(text: &str) -> Option<Color> {
    let hex = text.trim().strip_prefix('#')?;
    let full = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => hex.to_string(),
        _ => return None,
    };
    if !full.bytes().all(|x| x.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(&full, 16).ok()?;
    Some(Color::from_rgb_u8(
        (rgb >> 16) as u8,
        (rgb >> 8) as u8,
        rgb as u8,
    ))
}

fn sticker(value: &Value) -> Sticker {
    let file = value["img"].as_str().unwrap_or_default();
    let title = match file {
        "heart.png" => "爱心",
        "star.png" => "星星",
        "crown.png" => "皇冠",
        "note.png" => "音符",
        other => other,
    };
    let number = |key: &str, default: f32| value[key].as_f64().map(|v| v as f32).unwrap_or(default);
    Sticker {
        title: title.into(),
        file: file.into(),
        left: number("x", 40.),
        top: number("y", 60.),
        size: number("size", 8.),
        angle: number("rot", 0.),
        opacity: number("opacity", 1.),
        extra: value.to_string().into(),
        ..Default::default()
    }
}

fn stored_sticker(s: Sticker) -> Value {
    let mut out = serde_json::from_str::<Value>(&s.extra)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    out["img"] = json!(s.file.as_str());
    for (key, v) in [
        ("x", s.left),
        ("y", s.top),
        ("size", s.size),
        ("rot", s.angle),
        ("opacity", s.opacity),
    ] {
        if out[key].as_f64().is_none_or(|orig| orig as f32 != v) {
            out[key] = json!((f64::from(v) * 1000.).round() / 1000.);
        }
    }
    out
}

fn form_patch(d: &OverlayDraft<'_>) -> Result<Value, ConsoleError> {
    let num =
        |label: &str, s: SharedString, min: f64, max: f64| parse_range(label, &s, min, max, false);
    let mut panel = json!({
        "form":d.get_form().as_str(), "theme":d.get_theme().as_str(),
        "x":num("面板 X",d.get_panel_x(),0.,99.)?,
        "y":num("面板 Y",d.get_panel_y(),0.,99.)?,
        "w":num("面板宽度",d.get_panel_width(),10.,100.)?,
        "scale":num("内部字号",d.get_panel_scale(),50.,220.)?/100.,
        "bgOpacity":num("背景不透明度",d.get_panel_opacity(),0.,100.)?/100.,
        "listCount":parse_integer("队列显示行数",&d.get_list_count(),0,12)?,
        "barSec":parse_integer("预计时长",&d.get_bar_seconds(),30,900)?,
        "hdrText":d.get_header_text().as_str(), "brandText":d.get_brand_text().as_str(),
        "songFont":d.get_song_font().trim(), "timerFont":d.get_timer_font().trim(),
        "showArt":d.get_show_art(), "showCredit":d.get_show_credit(),
        "showNext":d.get_show_next(), "showList":d.get_show_list(),
        "showHistory":d.get_show_history(), "showBrand":d.get_show_brand(),
        "artMode":d.get_art_mode().as_str(),"artImage":d.get_art_image().as_str(),
        "hoverbar":d.get_hoverbar(),
        "decos":{"ribbon":d.get_ribbon(),"ribbonText":d.get_ribbon_text().as_str(),"star":d.get_star(),"ticket":d.get_ticket(),"ring":d.get_ring()},
    });
    if d.get_theme() == "custom" {
        for (key, label, input) in [
            ("ink", "文字", d.get_color_ink()),
            ("acc", "主色", d.get_color_acc()),
            ("bg", "底色", d.get_color_bg()),
        ] {
            if color(&input).is_none() {
                return Err(ConsoleError::invalid_argument(format!(
                    "请在「样式」中填写有效的{label}色值，例如 #E8B4C4"
                )));
            }
            panel["custom"][key] = json!(input.trim());
        }
    }
    let reveal = json!({
        "x":num("揭晓层 X",d.get_reveal_x(),0.,99.)?,
        "y":num("揭晓层 Y",d.get_reveal_y(),0.,99.)?,
        "w":num("揭晓层宽度",d.get_reveal_width(),5.,100.)?,
        "size":num("揭晓层字号",d.get_reveal_size(),1.,30.)?,
        "font":d.get_reveal_font().trim(),
    });
    let ambient = json!({
        "on":d.get_ambient_on(),"kind":d.get_ambient_kind().as_str(),
        "density":parse_integer("粒子数量",&d.get_density(),5,200)?,
        "speed":num("粒子速度",d.get_speed(),0.2,4.)?
    });
    let render_fps = parse_integer("叠层帧率", &d.get_render_fps(), 15, 60)?;
    let deco = d
        .get_stickers()
        .iter()
        .map(stored_sticker)
        .collect::<Vec<_>>();
    Ok(json!({"panel":panel,"reveal":reveal,"ambient":ambient,"deco":deco,"renderFps":render_fps}))
}

fn copy_url(ui: &ConsoleWindow) {
    use slint::platform::Clipboard::DefaultClipboard;

    let url = ui.global::<OverlayDraft>().get_url();
    let url = url.trim();
    if url.is_empty() {
        set_notice(ui, "叠层地址暂不可用", true);
        return;
    }

    // Slint 1.19 exposes the active platform through its generated-code API.
    let copied = slint::private_unstable_api::ensure_context().is_ok_and(|context| {
        let platform = context.platform();
        platform.set_clipboard_text(url, DefaultClipboard);
        platform.clipboard_text(DefaultClipboard).as_deref() == Some(url)
    });
    if copied {
        set_notice(ui, "叠层地址已复制", false);
    } else {
        set_notice(ui, "复制失败，请重试", true);
    }
}

pub(super) fn install(
    ui: &ConsoleWindow,
    bridge: Arc<dyn ConsoleBridge>,
    refresh_after_dispatch: bool,
) {
    let d = ui.global::<OverlayDraft>();
    d.set_url(bridge.preview_url().into());
    let weak = ui.as_weak();
    d.on_copy_url(move || {
        if let Some(ui) = weak.upgrade() {
            copy_url(&ui);
        }
    });
    let dir = bridge.frame_dir();
    let weak = ui.as_weak();
    d.on_load_art(move |name| {
        let art = dir
            .as_ref()
            .and_then(|dir| super::artwork::preview(dir, &name));
        if let Some(ui) = weak.upgrade() {
            ui.global::<OverlayDraft>().set_cover_uri(
                art.as_ref()
                    .map(|art| art.cover_uri.as_str())
                    .unwrap_or_default()
                    .into(),
            );
        }
        art.map(|art| art.preview).unwrap_or_default()
    });
    let pending = Rc::new(std::cell::RefCell::new(None::<super::artwork::Artwork>));
    let selection = Rc::clone(&pending);
    let weak = ui.as_weak();
    let picker = Arc::clone(&bridge);
    d.on_pick_art(move || {
        let Some(ui) = weak.upgrade() else { return };
        match picker.pick_artwork().and_then(|path| {
            path.map(|path| super::artwork::Artwork::load(&path))
                .transpose()
        }) {
            Ok(Some(art)) => {
                let d = ui.global::<OverlayDraft>();
                d.set_artwork(art.preview.clone());
                d.set_cover_uri(art.cover_uri.as_str().into());
                d.set_art_image(art.name.clone().into());
                d.set_art_mode("disc".into());
                d.set_dirty(true);
                selection.replace(Some(art));
                set_notice(&ui, "图片已载入预览，保存叠层后生效", false);
            }
            Err(e) => set_notice(&ui, &e, true),
            Ok(None) => {}
        }
    });
    d.on_parse_color(|text, otherwise| color(&text).unwrap_or(otherwise));
    let weak = ui.as_weak();
    d.on_preview(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_open_preview_requested()
        }
    });
    let weak = ui.as_weak();
    d.on_open_web(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_open_editor_requested()
        }
    });
    let weak = ui.as_weak();
    d.on_add_sticker(move |file| {
        let Some(ui) = weak.upgrade() else { return };
        let d = ui.global::<OverlayDraft>();
        let list = d.get_stickers();
        let Some(model) = list.as_any().downcast_ref::<VecModel<Sticker>>() else {
            return;
        };
        let offset = (model.row_count() % 5) as i32 * 4;
        model.push(sticker(
            &json!({"img":file.as_str(),"x":36+offset,"y":55+offset,"size":12,"rot":0,"opacity":1}),
        ));
        d.set_selected(model.row_count() as i32 - 1);
        d.set_dirty(true);
    });
    let weak = ui.as_weak();
    d.on_remove_sticker(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let d = ui.global::<OverlayDraft>();
        let list = d.get_stickers();
        let Some(model) = list.as_any().downcast_ref::<VecModel<Sticker>>() else {
            return;
        };
        if index >= 0 && (index as usize) < model.row_count() {
            model.remove(index as usize);
            d.set_selected(index.min(model.row_count() as i32 - 1));
            d.set_dirty(true);
        }
    });
    let weak = ui.as_weak();
    d.on_change_sticker(move |index, field, value| {
        let Some(ui) = weak.upgrade() else { return };
        let d = ui.global::<OverlayDraft>();
        let list = d.get_stickers();
        let Some(mut item) = list.row_data(index as usize) else {
            return;
        };
        if !value.is_finite() {
            return;
        }
        match field.as_str() {
            "x" => item.left = value.clamp(-20., 100.),
            "y" => item.top = value.clamp(-20., 100.),
            "size" => item.size = value.clamp(1., 80.),
            "angle" => item.angle = value.clamp(-360., 360.),
            "opacity" => item.opacity = value.clamp(0., 1.),
            _ => return,
        }
        list.set_row_data(index as usize, item);
        d.set_dirty(true);
    });
    let weak = ui.as_weak();
    let revert = Arc::clone(&bridge);
    let discard = Rc::clone(&pending);
    d.on_revert(move || {
        discard.take();
        let Some(ui) = weak.upgrade() else { return };
        let d = ui.global::<OverlayDraft>();
        d.set_dirty(false);
        d.set_baseline("".into());
        refresh_window(&ui, revert.as_ref(), false);
        set_notice(&ui, "已恢复上次保存的叠层", false);
    });
    let weak = ui.as_weak();
    d.on_save(move || {
        let Some(ui) = weak.upgrade() else { return };
        let d = ui.global::<OverlayDraft>();
        let result = form_patch(&d).and_then(|layout| {
            if let Some(art) = pending
                .borrow()
                .as_ref()
                .filter(|art| d.get_art_image() == art.name)
            {
                let dir = bridge
                    .frame_dir()
                    .ok_or_else(|| ConsoleError::invalid_argument("未配置唱片图片目录"))?;
                art.store(&dir).map_err(ConsoleError::invalid_argument)?;
            }
            bridge.dispatch(ConsoleCommand::UpdateOverlayLayout(layout), unix_time_ms())
        });
        match result {
            Ok(receipt) => {
                pending.take();
                d.set_dirty(false);
                d.set_conflict(false);
                d.set_baseline("".into());
                if refresh_after_dispatch {
                    refresh_window(&ui, bridge.as_ref(), false);
                }
                set_notice(&ui, &receipt.message, false);
            }
            Err(error) => set_notice(&ui, &error.diagnostic_text(), true),
        }
    });
}

pub(super) fn sync(ui: &ConsoleWindow, snapshot: &ConsoleSnapshot) {
    let d = ui.global::<OverlayDraft>();
    let o = &snapshot.overlay;
    d.set_song(
        snapshot
            .current
            .as_ref()
            .map(|x| x.title.as_str())
            .unwrap_or("等待点歌")
            .into(),
    );
    d.set_next(
        snapshot
            .queue
            .get(if snapshot.current.is_some() { 1 } else { 0 })
            .map(|x| x.title.as_str())
            .unwrap_or("")
            .into(),
    );
    d.set_timer(snapshot.song_text.clone().into());
    d.set_has_current(snapshot.current.is_some());
    d.set_live(snapshot.is_live);
    d.set_credit(
        snapshot
            .current
            .as_ref()
            .map(|x| x.credit.as_str())
            .unwrap_or("")
            .into(),
    );
    d.set_queue_count(snapshot.queue.len().min(12) as i32);
    d.set_history_count(snapshot.sung_count.max(0));
    d.set_hidden(snapshot.overlay_hidden);
    sync_form(&d, o);
    set_preview_clock(&d, snapshot.server_time, &o.timers);

    let state_key = preview_state_key(snapshot);
    let source_key = format!("{state_key:016x}");
    if d.get_preview_source_key() != source_key {
        let weak = ui.as_weak();
        let overlay = o.clone();
        d.on_tick_preview(move |elapsed| {
            let Some(ui) = weak.upgrade() else { return };
            let draft = ui.global::<OverlayDraft>();
            let elapsed = i64::from(elapsed);
            let now = preview_server_time(&draft).saturating_add(elapsed);
            render_preview(&draft, &overlay, state_key, now, elapsed);
        });
        d.set_preview_source_key(source_key.into());
    }
    // The initial snapshot arrives before the console window is shown.
    if (super::window_active(ui) && super::preview_selected(ui))
        || (d.get_scene_key().is_empty()
            && !ui.window().is_minimized()
            && !ui.window().is_visible())
    {
        d.invoke_tick_preview(0);
    }
}

fn sync_form(d: &OverlayDraft<'_>, o: &OverlaySnapshot) {
    let layout = &o.layout;
    let current = signature(layout);
    if d.get_dirty() {
        d.set_conflict(d.get_baseline() != current);
        return;
    }
    d.set_conflict(false);
    if d.get_baseline() == current {
        return;
    }
    let baseline = SharedString::from(current);
    d.set_preview_layout(baseline.clone());
    d.set_baseline(baseline);
    d.set_form(style_pack(&o.form).id.as_str().into());
    d.set_theme(o.theme.clone().into());
    d.set_panel_x(o.panel_x.clone().into());
    d.set_panel_y(o.panel_y.clone().into());
    d.set_panel_width(o.panel_width.clone().into());
    d.set_panel_scale(o.panel_scale.clone().into());
    d.set_panel_opacity(o.panel_opacity.clone().into());
    d.set_list_count(o.list_count.clone().into());
    d.set_header_text(o.header_text.clone().into());
    d.set_brand_text(o.brand_text.clone().into());
    d.set_song_font(o.song_font.clone().into());
    d.set_timer_font(o.timer_font.clone().into());
    d.set_reveal_x(o.reveal_x.clone().into());
    d.set_reveal_y(o.reveal_y.clone().into());
    d.set_reveal_width(o.reveal_width.clone().into());
    d.set_reveal_size(o.reveal_size.clone().into());
    d.set_reveal_font(o.reveal_font.clone().into());
    d.set_ambient_kind(o.ambient_kind.clone().into());
    d.set_show_art(o.show_art);
    d.set_show_credit(o.show_credit);
    d.set_show_next(o.show_next);
    d.set_show_list(o.show_list);
    d.set_show_history(o.show_history);
    d.set_show_brand(o.show_brand);
    d.set_ambient_on(o.ambient_on);
    let text = |path: &str, fallback: &str| -> SharedString {
        layout
            .pointer(path)
            .and_then(Value::as_str)
            .unwrap_or(fallback)
            .into()
    };
    let number = |path: &str, fallback: f64| -> SharedString {
        layout
            .pointer(path)
            .and_then(Value::as_f64)
            .unwrap_or(fallback)
            .to_string()
            .into()
    };
    let flag = |path: &str| {
        layout
            .pointer(path)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    d.set_art_mode(text("/panel/artMode", "disc"));
    d.set_art_image(text("/panel/artImage", ""));
    d.set_artwork(d.invoke_load_art(d.get_art_image()));
    d.set_bar_seconds(number("/panel/barSec", 240.));
    d.set_color_acc(text("/panel/custom/acc", "#E8B4C4"));
    d.set_color_ink(text("/panel/custom/ink", "#6E5563"));
    d.set_color_bg(text("/panel/custom/bg", "#FAECF1"));
    d.set_ribbon_text(text("/panel/decos/ribbonText", "LIVE"));
    d.set_ribbon(flag("/panel/decos/ribbon"));
    d.set_star(flag("/panel/decos/star"));
    d.set_ticket(flag("/panel/decos/ticket"));
    d.set_ring(flag("/panel/decos/ring"));
    d.set_hoverbar(layout.pointer("/panel/hoverbar") != Some(&Value::Bool(false)));
    d.set_density(number("/ambient/density", 40.));
    d.set_speed(number("/ambient/speed", 1.));
    d.set_render_fps(number("/renderFps", 30.));
    let stickers = layout["deco"]
        .as_array()
        .into_iter()
        .flatten()
        .map(sticker)
        .collect::<Vec<_>>();
    let selected = if stickers.is_empty() {
        -1
    } else {
        d.get_selected().clamp(0, stickers.len() as i32 - 1)
    };
    d.set_stickers(ModelRc::from(Rc::new(VecModel::from(stickers))));
    d.set_selected(selected);
}

fn merge_draft(target: &mut Value, patch: Value) {
    match (target, patch) {
        (Value::Object(base), Value::Object(fields)) => {
            for (field, value) in fields {
                merge_draft(base.entry(field).or_insert(Value::Null), value);
            }
        }
        (target, value) => *target = value,
    }
}

fn preview_state_key(snapshot: &ConsoleSnapshot) -> u64 {
    if snapshot.state_revision != 0 {
        return snapshot.state_revision;
    }
    let mut hasher = DefaultHasher::new();
    snapshot.overlay.state.hash(&mut hasher);
    hasher.finish()
}

fn preview_epoch_parts(server_time: i64) -> (i32, i32) {
    let minute = server_time
        .div_euclid(60_000)
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let remainder = server_time.rem_euclid(60_000) as i32;
    (minute, remainder)
}

fn preview_server_time(draft: &OverlayDraft<'_>) -> i64 {
    i64::from(draft.get_preview_epoch_minute())
        .saturating_mul(60_000)
        .saturating_add(i64::from(draft.get_preview_epoch_minute_ms()))
}

fn preview_timer_value(timers: &Value, field: &str) -> i32 {
    timers[field]
        .as_i64()
        .unwrap_or_default()
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn set_preview_clock(draft: &OverlayDraft<'_>, server_time: i64, timers: &Value) {
    let (minute, remainder) = preview_epoch_parts(server_time);
    if draft.get_preview_epoch_minute() != minute {
        draft.set_preview_epoch_minute(minute);
    }
    if draft.get_preview_epoch_minute_ms() != remainder {
        draft.set_preview_epoch_minute_ms(remainder);
    }
    let wall = preview_timer_value(timers, "wallMs");
    if draft.get_preview_base_wall_ms() != wall {
        draft.set_preview_base_wall_ms(wall);
    }
    let song = preview_timer_value(timers, "songMs");
    if draft.get_preview_base_song_ms() != song {
        draft.set_preview_base_song_ms(song);
    }
    let total = preview_timer_value(timers, "totalMs");
    if draft.get_preview_base_total_ms() != total {
        draft.set_preview_base_total_ms(total);
    }
    let rest = preview_timer_value(timers, "breakMs");
    if draft.get_preview_base_break_ms() != rest {
        draft.set_preview_base_break_ms(rest);
    }
}

fn preview_timer_bases(draft: &OverlayDraft<'_>) -> [i64; 4] {
    [
        i64::from(draft.get_preview_base_wall_ms()),
        i64::from(draft.get_preview_base_song_ms()),
        i64::from(draft.get_preview_base_total_ms()),
        i64::from(draft.get_preview_base_break_ms()),
    ]
}

#[cfg(test)]
fn timer_bases(timers: &Value) -> [i64; 4] {
    ["wallMs", "songMs", "totalMs", "breakMs"]
        .map(|field| timers[field].as_i64().unwrap_or_default())
}

#[cfg(test)]
fn preview_timers(overlay: &OverlaySnapshot, now: i64, elapsed: i64) -> Value {
    preview_timers_from_base(overlay, timer_bases(&overlay.timers), now, elapsed)
}

fn preview_timers_from_base(
    overlay: &OverlaySnapshot,
    base: [i64; 4],
    now: i64,
    elapsed: i64,
) -> Value {
    let mut timers = overlay.timers.clone();
    for (field, value) in ["wallMs", "songMs", "totalMs", "breakMs"]
        .into_iter()
        .zip(base)
    {
        timers[field] = json!(value);
    }
    timers["nowMs"] = json!(now);
    let state = &overlay.state;
    if !state["startedAt"].is_null() && state["endedAt"].is_null() {
        let mut advance = |field: &str| {
            let base = timers[field].as_i64().unwrap_or_default();
            timers[field] = json!(base.saturating_add(elapsed));
        };
        advance("wallMs");
        match state["status"].as_str() {
            Some("singing") => {
                advance("songMs");
                advance("totalMs");
            }
            Some("break") => advance("breakMs"),
            _ => {}
        }
    }
    timers
}

fn preview_fps(layout: &Value) -> i64 {
    layout["renderFps"]
        .as_i64()
        .unwrap_or(30)
        .clamp(15, PREVIEW_MAX_FPS)
}

fn scene_key(layout: &Value, state_key: u64, timers: &Value, singing: bool) -> String {
    let mut hasher = DefaultHasher::new();
    layout.hash(&mut hasher);
    state_key.hash(&mut hasher);
    let milliseconds = |field: &str| timers[field].as_i64().unwrap_or_default();
    for field in ["wallMs", "songMs", "totalMs", "breakMs"] {
        (milliseconds(field) / 1000).hash(&mut hasher);
    }
    if singing || layout["ambient"]["on"] == true || layout["panel"]["decos"]["star"] == true {
        let now = milliseconds("nowMs").max(0);
        let frame = now.saturating_mul(preview_fps(layout)) / 1000;
        frame.hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

fn update_walkman_image(draft: &OverlayDraft<'_>, key: String, svg: &str) -> bool {
    let Ok(image) = Image::load_from_svg_data(svg.as_bytes()) else {
        return false;
    };
    draft.set_scene_image(image);
    draft.set_scene_key(key.into());
    true
}

fn render_preview_svg(layout: &Value, state: &Value, timers: &Value, cover: &str) -> String {
    zhouzhou_domain::walkman_svg::render_with_cover_sized(
        layout,
        state,
        timers,
        Some(cover),
        PREVIEW_WIDTH,
        PREVIEW_HEIGHT,
    )
}

fn render_preview(
    draft: &OverlayDraft<'_>,
    overlay: &OverlaySnapshot,
    state_key: u64,
    now: i64,
    elapsed: i64,
) {
    let walkman = draft.get_form() == "walkman";
    let mut layout = overlay.layout.clone();
    if draft.get_dirty() {
        match form_patch(draft) {
            Ok(patch) => merge_draft(&mut layout, patch),
            Err(_) => {
                layout = serde_json::from_str(&draft.get_preview_layout()).unwrap_or(layout);
                merge_draft(
                    &mut layout,
                    json!({"panel": {"form": draft.get_form().as_str()}}),
                );
            }
        }
    }
    let state = &overlay.state;
    let singing = state["status"] == "singing" && state["endedAt"].is_null();
    let timers = preview_timers_from_base(overlay, preview_timer_bases(draft), now, elapsed);
    let reveal_active = state["reveal"]["at"].as_i64().is_some_and(|start| {
        let duration = state["settings"]["revealSeconds"].as_f64().unwrap_or(3.0) * 1000.0;
        (now.saturating_sub(start) as f64) < duration
    });
    let key = scene_key(&layout, state_key, &timers, singing || reveal_active);
    if draft.get_scene_key() == key {
        return;
    }
    if walkman {
        let cover = draft.get_cover_uri();
        let svg = render_preview_svg(&layout, state, &timers, cover.as_str());
        if !update_walkman_image(draft, key, &svg) {
            return;
        }
    } else {
        draft.set_scene_image(Image::default());
        draft.set_scene_key(key.into());
    }
    if draft.get_dirty() {
        draft.set_preview_layout(layout.to_string().into());
    }
    let scene = if draft.get_dirty() || overlay.walkman_scene.get("panel").is_none() {
        zhouzhou_domain::build_walkman_scene(&layout, state).to_value()
    } else {
        overlay.walkman_scene.clone()
    };
    apply_scene(draft, &scene);
    let bar_seconds = layout["panel"]["barSec"].as_f64().unwrap_or(240.0).max(1.0);
    draft.set_song_progress(if singing {
        (timers["songMs"].as_f64().unwrap_or_default() / (bar_seconds * 1000.0)).clamp(0.0, 1.0)
            as f32
    } else {
        0.0
    });
}

fn scene_rect(value: &Value) -> SceneRect {
    let number = |key: &str| value.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    SceneRect {
        x: number("x"),
        y: number("y"),
        w: number("w"),
        h: number("h"),
    }
}

fn apply_scene(d: &OverlayDraft, scene: &Value) {
    d.set_scene_panel(scene_rect(&scene["panel"]));
    d.set_scene_status(scene_rect(&scene["status"]));
    d.set_scene_art(scene_rect(&scene["art"]));
    d.set_scene_meta(scene_rect(&scene["meta"]));
    d.set_scene_progress(scene_rect(&scene["progress"]));
    d.set_scene_controls(scene_rect(&scene["controls"]));
    d.set_scene_nav(scene_rect(&scene["nav"]));
    d.set_scene_brand(scene_rect(&scene["brand"]));
    d.set_scene_has_art(!scene.get("art").is_none_or(Value::is_null));
    d.set_scene_has_brand(!scene.get("brand").is_none_or(Value::is_null));
    d.set_scene_font_em(scene.get("font_em").and_then(Value::as_f64).unwrap_or(1.85) as f32);
    d.set_scene_inner_padding(
        scene
            .get("inner_padding")
            .and_then(Value::as_f64)
            .unwrap_or(2.28) as f32,
    );
    d.set_scene_rows_origin_y(
        scene
            .get("rows_origin_y")
            .and_then(Value::as_f64)
            .unwrap_or(50.0) as f32,
    );
    d.set_scene_row_height(
        scene
            .get("row_height")
            .and_then(Value::as_f64)
            .unwrap_or(6.0) as f32,
    );
    d.set_scene_row_gap(scene.get("row_gap").and_then(Value::as_f64).unwrap_or(0.4) as f32);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_snapshot;
    use slint::platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PlatformError, WindowAdapter,
    };
    use zhouzhou_domain::SongLibrary;

    #[test]
    fn preview_keeps_server_state_and_advances_only_running_clocks() {
        let song = json!({
            "itemId": "q1", "title": "晴天", "source": "dyhub", "nick": "小舟",
            "kind": "blindbox", "value": "流行", "songId": "s1",
            "credit": {"artist": "歌手", "lyricist": "词作者", "composer": "曲作者"}
        });
        let mut view = json!({
            "state": {
                "status": "singing", "startedAt": 1000, "endedAt": null,
                "settings": {"statusTexts": {"singing": "演唱中", "break": "歇一会"}},
                "current": song, "queue": [song, {"itemId": "q2", "title": "下一首"}],
                "pending": [{"requestId": "r1", "nick": "小雨"}],
                "sung": [{"title": "开场曲", "nick": "小晴"}], "x": 2, "N": 3
            },
            "timers": {"wallMs": 9000, "songMs": 2000, "totalMs": 6000, "breakMs": 0},
            "serverTime": 10000
        });
        let playing = build_snapshot(&view, &SongLibrary::default());
        assert_eq!(playing.overlay.state, view["state"]);
        assert_eq!(
            preview_timers(&playing.overlay, 10250, 250),
            json!({"wallMs": 9250, "songMs": 2250, "totalMs": 6250, "breakMs": 0, "nowMs": 10250})
        );
        assert_eq!(playing.overlay.timers, view["timers"]);

        view["state"]["status"] = json!("break");
        view["state"]["break"] = json!({"startedAt": 9500, "resumeTo": "singing"});
        view["timers"]["breakMs"] = json!(500);
        let paused = build_snapshot(&view, &SongLibrary::default());
        assert_eq!(paused.overlay.state, view["state"]);
        assert_eq!(
            preview_timers(&paused.overlay, 11250, 1250),
            json!({"wallMs": 10250, "songMs": 2000, "totalMs": 6000, "breakMs": 1750, "nowMs": 11250})
        );
        view["state"]["endedAt"] = json!(10000);
        let ended = build_snapshot(&view, &SongLibrary::default());
        view["timers"]["nowMs"] = json!(12000);
        assert_eq!(preview_timers(&ended.overlay, 12000, 2000), view["timers"]);
    }

    #[test]
    fn preview_frame_changes_at_clock_and_animation_boundaries() {
        let layout = json!({"panel": {"form": "walkman"}});
        let first = json!({"nowMs": 10000, "wallMs": 1000});
        let tick = json!({"nowMs": 10250, "wallMs": 1250});
        let next = json!({"nowMs": 11000, "wallMs": 2000});
        let key = scene_key(&layout, 1, &first, false);
        assert_eq!(key, scene_key(&layout, 1, &tick, false));
        assert_ne!(key, scene_key(&layout, 1, &next, false));
        assert_ne!(key, scene_key(&layout, 2, &first, false));
        assert_ne!(
            scene_key(&layout, 1, &first, true),
            scene_key(&layout, 1, &tick, true)
        );
        for animated in [
            json!({"ambient": {"on": true}}),
            json!({"panel": {"decos": {"star": true}}}),
        ] {
            assert_ne!(
                scene_key(&animated, 1, &json!({"nowMs": 10000}), false),
                scene_key(&animated, 1, &json!({"nowMs": 10250}), false)
            );
        }
    }

    #[test]
    fn preview_caps_animation_fps_at_thirty() {
        let at_60 = json!({
            "renderFps": 60,
            "ambient": {"on": true},
            "panel": {"form": "walkman"}
        });
        let at_15 = json!({
            "renderFps": 15,
            "ambient": {"on": true},
            "panel": {"form": "walkman"}
        });
        assert_eq!(preview_fps(&at_60), 30);
        assert_eq!(preview_fps(&at_15), 15);
        let key = |layout: &Value, now_ms| scene_key(layout, 7, &json!({"nowMs": now_ms}), false);
        assert_eq!(key(&at_60, 10000), key(&at_60, 10017));
        assert_ne!(key(&at_60, 10000), key(&at_60, 10034));
        assert_eq!(key(&at_15, 10000), key(&at_15, 10066));
        assert_ne!(key(&at_15, 10000), key(&at_15, 10067));
    }

    #[test]
    fn preview_state_key_prefers_state_revision_and_falls_back_to_state_hash() {
        let view = json!({
            "state": {"status": "idle", "settings": {"layout": {"panel": {"form": "walkman"}}}},
            "timers": {},
            "serverTime": 10000
        });
        let mut snapshot = build_snapshot(&view, &SongLibrary::default());
        snapshot.state_revision = 42;
        let revision_key = preview_state_key(&snapshot);
        assert_eq!(revision_key, 42);
        snapshot.overlay.state["status"] = json!("singing");
        assert_eq!(preview_state_key(&snapshot), revision_key);

        snapshot.state_revision = 0;
        let hashed = preview_state_key(&snapshot);
        snapshot.overlay.state["status"] = json!("break");
        assert_ne!(preview_state_key(&snapshot), hashed);
        assert_eq!(
            preview_state_key(&snapshot),
            preview_state_key(&snapshot.clone())
        );
    }

    #[test]
    fn preview_renders_half_resolution_svg() {
        let layout = json!({"panel": {"form": "walkman", "showArt": false}});
        let state = json!({
            "startedAt": null,
            "endedAt": null,
            "status": "idle",
            "queue": [],
            "current": null,
            "sung": []
        });
        let timers = json!({"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0});
        let svg = render_preview_svg(&layout, &state, &timers, "");
        assert!(svg.contains(r#"width="540" height="960" viewBox="0 0 1080 1920""#));
    }

    struct PreviewPlatform;

    impl Platform for PreviewPlatform {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }

        fn set_clipboard_text(&self, text: &str, _clipboard: slint::platform::Clipboard) {
            *test_clipboard().lock().unwrap() = text.to_string();
        }

        fn clipboard_text(&self, _clipboard: slint::platform::Clipboard) -> Option<String> {
            Some(test_clipboard().lock().unwrap().clone())
        }
    }

    fn test_clipboard() -> &'static std::sync::Mutex<String> {
        static CLIPBOARD: std::sync::OnceLock<std::sync::Mutex<String>> =
            std::sync::OnceLock::new();
        CLIPBOARD.get_or_init(|| std::sync::Mutex::new(String::new()))
    }

    fn preview_window() -> ConsoleWindow {
        slint::platform::set_platform(Box::new(PreviewPlatform)).ok();
        ConsoleWindow::new().unwrap()
    }

    #[test]
    fn preview_animates_only_on_overlay_editor_page() {
        let ui = preview_window();
        ui.set_tab(0);
        ui.set_dock_tab(0);
        assert!(!super::super::preview_selected(&ui));
        assert!(!super::super::preview_animating(&ui));
        ui.set_dock_tab(2);
        assert!(super::super::preview_selected(&ui));
        assert!(!super::super::preview_animating(&ui));
        ui.set_tab(7);
        assert!(super::super::preview_selected(&ui));
        assert!(super::super::preview_animating(&ui));
        ui.set_tab(2);
        assert!(!super::super::preview_selected(&ui));
        assert!(!super::super::preview_animating(&ui));
    }

    #[test]
    fn minimized_preview_defers_pushed_frames_until_restore() {
        let ui = preview_window();
        ui.set_tab(7);
        ui.show().unwrap();
        let draft = ui.global::<OverlayDraft>();
        let mut view = json!({
            "state": {"status":"idle", "settings":{"layout":{"panel":{"form":"walkman"}}}},
            "timers":{}, "serverTime":10000
        });
        sync(&ui, &build_snapshot(&view, &SongLibrary::default()));
        let initial = draft.get_scene_key();
        assert!(!initial.is_empty());
        ui.window().set_minimized(true);
        assert!(!super::super::window_active(&ui));
        view["state"]["sung"] = json!([{"title":"test"}]);
        sync(&ui, &build_snapshot(&view, &SongLibrary::default()));
        assert_eq!(draft.get_scene_key(), initial);
        ui.window().set_minimized(false);
        assert!(super::super::window_active(&ui));
        draft.invoke_tick_preview(1000);
        assert_ne!(draft.get_scene_key(), initial);
        ui.hide().unwrap();
        assert!(!super::super::window_active(&ui));
    }

    #[test]
    fn invalid_draft_keeps_last_layout_while_playback_and_state_updates_continue() {
        let ui = preview_window();
        let draft = ui.global::<OverlayDraft>();
        let mut view = json!({
            "state": {
                "status": "singing", "startedAt": 1000, "endedAt": null,
                "settings": {"layout": {"panel": {"form": "walkman", "w": 52, "barSec": 100}}}
            },
            "timers": {"wallMs": 9000, "songMs": 2000, "totalMs": 6000, "breakMs": 0},
            "serverTime": 10000
        });
        sync(&ui, &build_snapshot(&view, &SongLibrary::default()));
        draft.set_dirty(true);
        draft.set_panel_width("43".into());
        draft.invoke_tick_preview(0);
        let valid = draft.get_scene_image();
        assert_ne!(valid, Image::default());
        draft.set_panel_width("".into());
        assert!(form_patch(&draft).is_err());
        draft.invoke_tick_preview(1000);
        assert_eq!(draft.get_scene_panel().w, 43.0);
        assert_eq!(draft.get_song_progress(), 0.03);
        assert_ne!(draft.get_scene_image(), valid);

        view["timers"]["songMs"] = json!(4000);
        view["serverTime"] = json!(12000);
        sync(&ui, &build_snapshot(&view, &SongLibrary::default()));
        draft.invoke_tick_preview(0);
        assert_eq!(draft.get_scene_panel().w, 43.0);
        assert_eq!(draft.get_song_progress(), 0.04);
        assert!(draft.get_panel_width().is_empty());
        draft.set_panel_width("61".into());
        draft.invoke_tick_preview(0);
        assert_eq!(draft.get_scene_panel().w, 61.0);
    }

    #[test]
    fn failed_svg_decode_preserves_the_last_image_and_allows_the_same_key_to_retry() {
        let ui = preview_window();
        let draft = ui.global::<OverlayDraft>();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><circle cx="5" cy="5" r="4"/></svg>"#;
        assert!(update_walkman_image(&draft, "old".into(), svg));
        let previous = draft.get_scene_image();
        assert!(!update_walkman_image(&draft, "next".into(), "<svg"));
        assert_eq!(draft.get_scene_key(), "old");
        assert_eq!(draft.get_scene_image(), previous);
        assert!(draft.get_scene_image_ready());
        assert!(update_walkman_image(&draft, "next".into(), svg));
        assert_eq!(draft.get_scene_key(), "next");
        assert_ne!(draft.get_scene_image(), previous);
    }

    #[test]
    fn preview_reuses_static_image_and_refreshes_dirty_draft_on_ticks_and_pushes() {
        let ui = preview_window();
        let draft = ui.global::<OverlayDraft>();
        let mut view = json!({
            "state": {
                "status": "idle", "startedAt": null, "endedAt": null, "sung": [],
                "settings": {"layout": {"panel": {"form": "walkman", "showHistory": true}}}
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "serverTime": 10000
        });
        sync(&ui, &build_snapshot(&view, &SongLibrary::default()));
        assert_eq!(ui.get_tab(), 0);
        assert!(draft.get_scene_image_ready());
        let initial = draft.get_scene_image();
        assert_ne!(initial, Image::default());
        draft.invoke_tick_preview(2000);
        assert_eq!(draft.get_scene_image(), initial);

        draft.set_panel_width("43".into());
        draft.set_dirty(true);
        draft.invoke_tick_preview(2000);
        assert!(draft.get_scene_image_ready());
        let resized = draft.get_scene_image();
        assert_ne!(resized, initial);
        assert_eq!(draft.get_scene_panel().w, 43.0);
        let height = draft.get_scene_panel().h;
        draft.invoke_tick_preview(2250);
        assert_eq!(draft.get_scene_image(), resized);

        view["state"]["sung"] = json!([{"title": "开场曲", "nick": "小晴", "source": "dyhub"}]);
        sync(&ui, &build_snapshot(&view, &SongLibrary::default()));
        draft.invoke_tick_preview(0);
        assert_ne!(draft.get_scene_image(), resized);
        assert!(draft.get_scene_panel().h > height);
        assert_eq!(draft.get_scene_panel().w, 43.0);
        assert!(draft.get_dirty());

        draft.set_form("list".into());
        draft.invoke_tick_preview(0);
        assert!(!draft.get_scene_image_ready());
        assert_eq!(draft.get_scene_image(), Image::default());
        draft.set_form("walkman".into());
        draft.invoke_tick_preview(0);
        assert!(draft.get_scene_image_ready());
        assert_ne!(draft.get_scene_image(), Image::default());
    }

    #[test]
    fn same_revision_updates_preview_clock_and_timer_base() {
        let ui = preview_window();
        let draft = ui.global::<OverlayDraft>();
        let mut view = json!({
            "state": {
                "status": "singing", "startedAt": 1000, "endedAt": null,
                "settings": {"layout": {"panel": {"form": "walkman", "barSec": 100}}}
            },
            "timers": {"wallMs": 9000, "songMs": 2000, "totalMs": 6000, "breakMs": 0},
            "serverTime": 10000
        });
        let mut snapshot = build_snapshot(&view, &SongLibrary::default());
        snapshot.state_revision = 9;
        sync(&ui, &snapshot);
        let source_key = draft.get_preview_source_key();
        assert_eq!(source_key, format!("{:016x}", 9_u64));

        view["timers"]["wallMs"] = json!(11000);
        view["timers"]["songMs"] = json!(4000);
        view["serverTime"] = json!(12000);
        let mut updated = build_snapshot(&view, &SongLibrary::default());
        updated.state_revision = 9;
        sync(&ui, &updated);
        assert_eq!(draft.get_preview_source_key(), source_key);
        draft.invoke_tick_preview(0);
        assert_eq!(draft.get_song_progress(), 0.04);
        assert_eq!(draft.get_preview_epoch_minute_ms(), 12000);
    }

    #[test]
    fn sticker_retains_unknown_fields_and_fractional_values() {
        let original = json!({"img":"heart.png","x":5.15,"y":61,"size":8,"rot":-14,"opacity":0.73,"ext":{"v":1}});
        assert_eq!(stored_sticker(sticker(&original)), original);
    }
    #[test]
    fn editor_validates_hex_color() {
        assert_eq!(color("#abc"), color("#AABBCC"));
        assert!(color("abcdef").is_none() && color("#12zz12").is_none());
    }
}
