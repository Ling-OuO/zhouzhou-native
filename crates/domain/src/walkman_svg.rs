//! Canonical walkman renderer shared by the native editor and the OBS adapter.
//! The renderer deliberately emits a self-contained SVG. This keeps geometry,
//! typography, shadows and controls in one implementation instead of trying
//! to keep a Slint layout and a CSS layout visually synchronized.

use std::{borrow::Cow, fmt::Write, sync::OnceLock};

use serde_json::Value;

use crate::overlay_scene::{build_walkman_scene, SceneRect, WalkmanScene};
use crate::walkman_fonts::{label, measure};

mod disc;
mod reveal;

const STAGE_W: f32 = 1080.0;
const STAGE_H: f32 = 1920.0;
const UNIT: f32 = STAGE_W / 100.0;

const HEART_PNG: &[u8] = include_bytes!("../../../assets/deco/heart.png");
const STAR_PNG: &[u8] = include_bytes!("../../../assets/deco/star.png");
const CROWN_PNG: &[u8] = include_bytes!("../../../assets/deco/crown.png");
const NOTE_PNG: &[u8] = include_bytes!("../../../assets/deco/note.png");

fn base64(data: &[u8]) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    STANDARD.encode(data)
}

pub fn cover_uri(data: &[u8]) -> Option<String> {
    use image::{ImageFormat, ImageReader};
    use std::io::Cursor;
    if data.len() > 8 * 1024 * 1024 {
        return None;
    }
    let format = image::guess_format(data).ok()?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return None;
    }
    let (width, height) = ImageReader::with_format(Cursor::new(data), format)
        .into_dimensions()
        .ok()?;
    if width == 0 || height == 0 || width.max(height) > 4096 {
        return None;
    }
    let decoded = image::load_from_memory_with_format(data, format).ok()?;
    encode_cover(&decoded)
}

pub fn encode_cover(decoded: &image::DynamicImage) -> Option<String> {
    use std::io::Cursor;
    let (width, height) = (decoded.width(), decoded.height());
    let edge = width.min(height);
    if edge == 0 || width.max(height) > 4096 {
        return None;
    }
    let square = decoded.crop_imm((width - edge) / 2, (height - edge) / 2, edge, edge);
    let bounded = if edge > 768 {
        square.thumbnail(768, 768)
    } else {
        square
    };
    let mut bytes = Cursor::new(Vec::new());
    bounded.write_to(&mut bytes, image::ImageFormat::Png).ok()?;
    Some(format!("data:image/png;base64,{}", base64(bytes.get_ref())))
}

fn deco_bytes(name: &str) -> Option<&'static [u8]> {
    match name {
        "heart.png" => Some(HEART_PNG),
        "star.png" => Some(STAR_PNG),
        "crown.png" => Some(CROWN_PNG),
        "note.png" => Some(NOTE_PNG),
        _ => None,
    }
}

fn deco_data_uri(name: &str) -> Option<&'static str> {
    static HEART: OnceLock<String> = OnceLock::new();
    static STAR: OnceLock<String> = OnceLock::new();
    static CROWN: OnceLock<String> = OnceLock::new();
    static NOTE: OnceLock<String> = OnceLock::new();
    let slot = match name {
        "heart.png" => &HEART,
        "star.png" => &STAR,
        "crown.png" => &CROWN,
        "note.png" => &NOTE,
        _ => return None,
    };
    let bytes = deco_bytes(name)?;
    Some(slot.get_or_init(|| format!("data:image/png;base64,{}", base64(bytes))))
}

fn escape(text: &str) -> Cow<'_, str> {
    if !text.contains(['&', '<', '>', '"', '\'']) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 8);
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    Cow::Owned(out)
}

fn number(object: &Value, key: &str, fallback: f32) -> f32 {
    object
        .get(key)
        .and_then(Value::as_f64)
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
}

fn rect(origin: (f32, f32), value: SceneRect) -> (f32, f32, f32, f32) {
    (
        origin.0 + value.x * UNIT,
        origin.1 + value.y * UNIT,
        value.w * UNIT,
        value.h * UNIT,
    )
}

fn mmss(milliseconds: i64) -> String {
    let seconds = (milliseconds.max(0) / 1000) as u64;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn hex_color(value: &str, fallback: &str) -> String {
    let trimmed = value.trim();
    let value = if trimmed.is_empty() {
        fallback
    } else {
        trimmed
    };
    let value = value.strip_prefix('#').unwrap_or(value);
    if value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        format!("#{value}")
    } else {
        fallback.to_string()
    }
}

fn theme_colors(panel: &Value) -> (&'static str, &'static str, &'static str, &'static str) {
    match panel
        .get("theme")
        .and_then(Value::as_str)
        .unwrap_or("sakura")
    {
        "lavender" => ("#EEEAF8", "#5E5873", "#C4B5E8", "#5F5978"),
        "mint" => ("#E8F4F1", "#4F6862", "#A9D6CB", "#4B6960"),
        "beige" => ("#F4EDE4", "#6A5D52", "#D9BFA8", "#68594B"),
        _ => ("#FAECF1", "#6E5563", "#E8B4C4", "#6F5061"),
    }
}

fn field<'a>(object: &'a Value, key: &str, fallback: &'a str) -> &'a str {
    object[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or(fallback)
}

pub(crate) fn current_title(state: &Value) -> String {
    let current = &state["current"];
    if current.is_null() {
        return field(&state["settings"]["statusTexts"], "empty", "等待点歌").to_owned();
    }
    item_title(current)
}

fn requester(item: &Value) -> &str {
    if item["source"] == "manual" {
        ""
    } else {
        field(item, "nick", "")
    }
}

fn current_credit(current: &Value) -> String {
    let mut parts = Vec::new();
    let nick = requester(current);
    if !nick.is_empty() {
        parts.push(format!("{nick} 点"));
    }
    let credits = [
        ("artist", "原唱"),
        ("lyricist", "作词"),
        ("composer", "作曲"),
    ]
    .into_iter()
    .filter_map(|(key, name)| {
        let value = field(&current["credit"], key, "").trim();
        (!value.is_empty()).then(|| format!("{name} {value}"))
    })
    .collect::<Vec<_>>();
    if !credits.is_empty() {
        parts.push(credits.join(" · "));
    }
    parts.join(" ｜ ")
}

fn item_title(item: &Value) -> String {
    if item["kind"] == "blindbox" && item["songId"].is_null() {
        return format!("盲盒 · {}", field(item, "value", ""));
    }
    field(item, "title", field(item, "value", "—")).to_owned()
}

fn clock(milliseconds: i64) -> String {
    if milliseconds < 3_600_000 {
        return mmss(milliseconds);
    }
    format!(
        "{:02}:{}",
        milliseconds / 3_600_000,
        mmss(milliseconds % 3_600_000)
    )
}

fn status_text(state: &Value) -> &str {
    let texts = &state["settings"]["statusTexts"];
    let status = field(state, "status", "idle");
    let (key, fallback) = if state["startedAt"].is_null() {
        ("prestream", "未开播")
    } else if !state["endedAt"].is_null() {
        ("ended", "已结束")
    } else if status == "idle" && state["queue"].as_array().is_none_or(Vec::is_empty) {
        ("empty", "当前无歌曲排队")
    } else {
        (
            status,
            match status {
                "singing" => "唱歌中",
                "break" => "中场休息",
                "idle" => "待唱",
                other => other,
            },
        )
    };
    texts[key].as_str().unwrap_or(fallback)
}

struct Palette {
    paper: String,
    ink: String,
    sub: String,
    accent: String,
    second: String,
    third: String,
    opacity: f32,
}

impl Palette {
    fn new(panel: &Value) -> Self {
        let theme = field(panel, "theme", "sakura");
        let (paper, ink, accent, sub) = theme_colors(panel);
        let (second, third) = match theme {
            "lavender" => ("#A9C9E6", "#EBC7DA"),
            "mint" => ("#C8D9A8", "#F2D0C4"),
            "beige" => ("#C9B9C9", "#B9C8BC"),
            _ => ("#C7B5E3", "#F2D3C2"),
        };
        let color = |key, default| {
            if theme == "custom" {
                hex_color(field(&panel["custom"], key, ""), default)
            } else {
                String::from(default)
            }
        };
        Self {
            paper: color("bg", paper),
            ink: color("ink", ink),
            sub: color("sub", sub),
            accent: color("acc", accent),
            second: color("acc2", second),
            third: color("acc3", third),
            opacity: number(panel, "bgOpacity", 0.78).clamp(0.0, 1.0),
        }
    }
}

fn queue_limit(panel: &Value) -> usize {
    panel["listCount"]
        .as_i64()
        .filter(|count| *count != 0)
        .unwrap_or(5)
        .clamp(3, 5) as usize
}

fn visible_queue<'a>(panel: &Value, state: &'a Value) -> &'a [Value] {
    if state["startedAt"].is_null() || !state["endedAt"].is_null() || panel["showList"] == false {
        return &[];
    }
    state["queue"].as_array().map_or(&[], Vec::as_slice)
}

/// The preview must advance timers.wallMs even while the song clock is idle.
pub fn queue_scroll_active(panel: &Value, state: &Value) -> bool {
    visible_queue(panel, state).len() > queue_limit(panel)
}

// Whole rows skipped and fractional upward displacement, synchronized with OBS.
fn queue_offset(overflow: usize, wall_ms: i64) -> (usize, f32) {
    if overflow == 0 {
        return (0, 0.0);
    }
    const STEP: u64 = 3600;
    const MOVE: u64 = 620;
    let elapsed = wall_ms.max(0) as u64;
    let step = (elapsed / STEP % (2 * overflow as u64)) as usize;
    let t = (elapsed % STEP).saturating_sub(STEP - MOVE) as f64 / MOVE as f64;
    let ease = (t * t * t * (t * (6.0 * t - 15.0) + 10.0)) as f32;
    if step < overflow {
        (step, ease)
    } else if ease == 0.0 {
        (2 * overflow - step, 0.0)
    } else {
        (2 * overflow - step - 1, 1.0 - ease)
    }
}

struct Painter<'a> {
    scene: WalkmanScene,
    panel: &'a Value,
    state: &'a Value,
    timers: &'a Value,
    palette: Palette,
    song: &'a str,
    timer: &'a str,
    em: f32,
    origin: (f32, f32),
}

impl Painter<'_> {
    fn live(&self) -> bool {
        !self.state["startedAt"].is_null() && self.state["endedAt"].is_null()
    }
    fn performing(&self) -> bool {
        self.state["status"] == "singing"
            || (self.state["status"] == "break" && self.state["break"]["resumeTo"] == "singing")
    }
    fn time(&self, key: &str) -> i64 {
        self.timers[key].as_i64().unwrap_or(0)
    }
    fn history_limit(&self) -> usize {
        self.panel["listCount"]
            .as_u64()
            .filter(|count| *count > 0)
            .unwrap_or(5)
            .min(12) as usize
    }

    fn panel_background(&self, svg: &mut String) {
        let (left, top) = self.origin;
        let width = self.scene.panel.w * UNIT;
        let height = self.scene.panel.h * UNIT;
        let em = self.em;
        let radius = (2.3 * em).min(width / 2.0).min(height / 2.0);
        let border = 0.115 * em;
        let Palette {
            paper,
            accent,
            second,
            third,
            opacity,
            ..
        } = &self.palette;
        let angle = 15.0_f32.to_radians();
        let gradient_length = width * angle.sin() + height * angle.cos();
        let grad_x = 0.5 * gradient_length * angle.sin() / width;
        let grad_y = 0.5 * gradient_length * angle.cos() / height;
        let _ = write!(
            svg,
            r##"<defs>
<linearGradient id="glass" x1="{:.6}" y1="{:.6}" x2="{:.6}" y2="{:.6}"><stop stop-color="#fff" stop-opacity=".55"/><stop offset=".32" stop-color="#fff" stop-opacity="0"/></linearGradient>
<linearGradient id="fill"><stop stop-color="{accent}"/><stop offset="1" stop-color="{second}"/></linearGradient>
<linearGradient id="art" x1="0.122" y1="-.04" x2=".878" y2="1.04"><stop stop-color="{accent}"/><stop offset=".62" stop-color="{second}"/><stop offset="1" stop-color="{third}"/></linearGradient>
<clipPath id="panelClip"><rect x="{left:.2}" y="{top:.2}" width="{width:.2}" height="{height:.2}" rx="{radius:.2}"/></clipPath>"##,
            0.5 - grad_x,
            0.5 - grad_y,
            0.5 + grad_x,
            0.5 + grad_y
        );
        for (name, offset, blur, alpha) in [
            ("panelShadow", 0.9, 1.25, 0.18),
            ("buttonShadow", 0.23, 0.46, 0.14),
            ("knobShadow", 0.08, 0.19, 0.28),
            ("rowShadow", 0.3, 0.45, 0.12),
            ("discShadow", 0.8, 1.0, 0.26),
            ("artShadow", 0.3, 0.55, 0.12),
        ] {
            let _ = write!(
                svg,
                r##"<filter id="{name}" x="-55%" y="-80%" width="210%" height="280%" color-interpolation-filters="sRGB"><feDropShadow dx="0" dy="{:.3}" stdDeviation="{:.3}" flood-color="#463246" flood-opacity="{alpha}"/></filter>"##,
                offset * em,
                blur * em
            );
        }
        let _ = write!(
            svg,
            r##"<filter id="stickerShadow" x="-80%" y="-80%" width="260%" height="260%" color-interpolation-filters="sRGB"><feDropShadow dx="0" dy="4.32" stdDeviation="10.8" flood-color="#000" flood-opacity=".25"/></filter>
<filter id="innerGlow" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="{:.2}"/></filter></defs>"##,
            0.3 * em
        );
        let shape = format!(
            r#"x="{left:.2}" y="{top:.2}" width="{width:.2}" height="{height:.2}" rx="{radius:.2}""#
        );
        let inset = |amount: f32| {
            format!(
                r#"x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" rx="{:.2}""#,
                left + amount,
                top + amount,
                width - 2.0 * amount,
                height - 2.0 * amount,
                (radius - amount).max(0.0)
            )
        };
        let inside = inset(border / 2.0);
        let _ = write!(
            svg,
            r##"<rect {shape} fill="{paper}" fill-opacity="{opacity:.3}" filter="url(#panelShadow)"/>
<g clip-path="url(#panelClip)">
<rect {inside} fill="none" stroke="#fff" stroke-opacity=".75" stroke-width="{border:.3}"/>
<rect {} fill="url(#glass)"/>
<rect {shape} transform="translate(0 {:.2})" fill="none" stroke="#fff" stroke-opacity=".35" stroke-width="{:.2}" filter="url(#innerGlow)"/>
<path d="M{:.2} {:.2} a{:.2} {:.2} 0 0 1 {:.2} {:.2} h{:.2} a{:.2} {:.2} 0 0 1 {:.2} {:.2}" stroke="#fff" stroke-opacity=".95" stroke-width="{:.2}" fill="none"/>"##,
            inset(border),
            -0.23 * em,
            border * 2.0,
            left + border,
            top + radius,
            radius - border,
            radius - border,
            radius - border,
            border - radius,
            width - 2.0 * radius,
            radius - border,
            radius - border,
            radius - border,
            radius - border,
            0.08 * em
        );
    }

    fn ribbon_side(&self) -> f32 {
        if self.panel["decos"]["ribbon"] != true {
            return 0.0;
        }
        // The corner has equal legs. Cover art starts closer to the top than the song title.
        let side = if self.scene.art.is_some() { 4.3 } else { 5.35 };
        (side * self.em).min(self.scene.panel.w * UNIT * 0.34)
    }

    fn ribbon(&self, svg: &mut String) {
        let side = self.ribbon_side();
        if side == 0.0 {
            return;
        }
        let text = self.panel["decos"]["ribbonText"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("LIVE");
        // The two edges intersect the panel at x+y=inner and x+y=side.
        // Their midline meets the corner bisector at x=y=(side+inner)/4.
        let inner = side * 0.68;
        let center = (side + inner) / 4.0;
        let (x, y) = self.origin;
        let _ = write!(
            svg,
            r##"<g id="ribbon" transform="translate({x:.2} {y:.2})"><title>{}</title><path d="M0 {inner:.2} L{inner:.2} 0 H{side:.2} L0 {side:.2} Z" fill="{}"/><g transform="translate({center:.2} {center:.2}) rotate(-45)" fill="#fff">"##,
            escape(text),
            self.palette.accent,
        );
        svg.push_str(&label(
            text,
            self.song,
            side * 0.145,
            0.0,
            0.0,
            inner * std::f32::consts::SQRT_2 - side * 0.095,
            800,
            side * 0.009,
            "middle",
        ));
        svg.push_str("</g></g>");
    }

    fn status(&self, svg: &mut String) {
        let (left, top, width, _) = rect(self.origin, self.scene.status);
        let side = self.ribbon_side();
        let normal_size = self.em * 0.85;
        let center_y = top + normal_size * 0.6;
        let mut clock_x = left + 0.3 * normal_size;
        if side > 0.0 {
            let ribbon_right = self.origin.0 + side - (top - self.origin.1);
            clock_x = clock_x.max(ribbon_right + 0.65 * normal_size);
        }
        let right = left + width - 0.3 * normal_size;
        let size = if side > 0.0 {
            normal_size.min((right - clock_x).max(0.0) / 10.0)
        } else {
            normal_size
        };
        let clock = clock(self.time("wallMs"));
        let status = status_text(self.state);
        let queue_count = if self.live() {
            self.state["queue"].as_array().map_or(0, Vec::len)
        } else {
            0
        }
        .to_string();
        let count_width = measure(&queue_count, self.timer, size, 700, 0.0);
        let clock_width = measure(&clock, self.timer, size, 700, 0.0);
        let icons_x = right - (2.0 * 1.08 + 0.7 + 0.25) * size - count_width;
        let clock_end = clock_x + clock_width;
        let mut status_x = (clock_end + icons_x) / 2.0;
        let mut status_width = (icons_x - clock_end).max(0.0);
        if side > 0.0 {
            status_width = (status_width - 1.2 * size).max(0.0);
            let natural = measure(status, self.song, size, 700, 0.08 * size);
            let slack = (status_width - natural).max(0.0) / 2.0;
            status_x = (left + width / 2.0).clamp(status_x - slack, status_x + slack);
        }
        let sub = &self.palette.sub;
        let _ = write!(
            svg,
            r#"<g id="status" fill="{sub}"><title>{} · {clock} · {queue_count}</title>"#,
            escape(status)
        );
        svg.push_str(&label(
            &clock,
            self.timer,
            size,
            clock_x,
            center_y,
            clock_width + 1.0,
            700,
            0.0,
            "start",
        ));
        svg.push_str(&label(
            status,
            self.song,
            size,
            status_x,
            center_y,
            status_width,
            700,
            0.08 * size,
            "middle",
        ));
        svg.push_str(&label(
            &queue_count,
            self.timer,
            size,
            icons_x + 1.33 * size,
            center_y,
            count_width + 1.0,
            700,
            0.0,
            "start",
        ));
        let _ = write!(
            svg,
            r#"<g fill="none" stroke="{sub}" stroke-width="2" stroke-linecap="round">"#
        );
        icon(
            svg,
            icons_x + 0.54 * size,
            center_y,
            size * 1.08,
            r#"<path d="M4 6h16M4 12h16M4 18h10"/>"#,
        );
        icon(
            svg,
            right - 0.54 * size,
            center_y,
            size * 1.08,
            r#"<circle cx="12" cy="5" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="12" cy="19" r="1"/>"#,
        );
        svg.push_str("</g></g>");
    }

    fn metadata(&self, svg: &mut String) {
        let (left, top, width, height) = rect(self.origin, self.scene.meta);
        let center = left + width / 2.0;
        let available = (width - 4.0 * self.em).max(0.0);
        let show_credit = self.panel["showCredit"] != false;
        let title_h = height - if show_credit { 1.392 * self.em } else { 0.0 };
        let size = title_h / 1.35;
        let title = current_title(self.state);
        let sub = &self.palette.sub;
        let _ = write!(svg, r#"<g id="current"><title>{}</title>"#, escape(&title));
        svg.push_str(&label(
            &title,
            self.song,
            size,
            center,
            top + title_h * 0.5,
            available + 0.25,
            900,
            0.02 * size,
            "middle",
        ));
        let _ = write!(svg, r#"</g><g fill="{sub}">"#);
        if show_credit {
            let credit = current_credit(&self.state["current"]);
            if !credit.is_empty() {
                let _ = write!(svg, "<title>{}</title>", escape(&credit));
                svg.push_str(&label(
                    &credit,
                    self.song,
                    0.96 * self.em,
                    center,
                    top + height - 0.624 * self.em,
                    available,
                    700,
                    0.0,
                    "middle",
                ));
            }
        }
        let _ = write!(svg, r#"<g fill="none" stroke="{sub}" stroke-width="1.6">"#);
        icon(
            svg,
            left + width - 0.7 * self.em,
            top + height / 2.0,
            self.em * 1.4,
            r#"<path d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8L3.5 9.7l5.9-.9z"/>"#,
        );
        svg.push_str("</g></g>");
    }
    fn progress(&self, svg: &mut String) {
        let (left, top, width, height) = rect(self.origin, self.scene.progress);
        let em = self.em;
        let song_ms = self.time("songMs");
        let duration = number(self.panel, "barSec", 240.0).max(1.0) * 1000.0;
        let paused = self.state["status"] == "break";
        let fill = if self.performing() {
            width * (song_ms as f32 / duration).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let center_y = top + height * 0.5;
        let knob = left + fill;
        let elapsed = mmss(song_ms);
        let estimate = if paused {
            format!("休息 {}", mmss(self.time("breakMs")))
        } else {
            mmss(duration as i64)
        };
        let sub = &self.palette.sub;
        let _ = write!(
            svg,
            r##"<g id="progress" fill="{sub}"><title>{elapsed} / {estimate}</title>
<rect x="{left:.2}" y="{top:.2}" width="{width:.2}" height="{height:.2}" rx="{height:.2}" fill="#fff" fill-opacity=".7"/>
<rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" rx="{height:.2}" fill="none" stroke="#000" stroke-opacity=".03" stroke-width="{:.3}"/>
<rect x="{left:.2}" y="{top:.2}" width="{fill:.2}" height="{height:.2}" rx="{height:.2}" fill="url(#fill)"/>
<circle cx="{knob:.2}" cy="{center_y:.2}" r="{:.2}" fill="#fff" fill-opacity=".45"/>
<circle cx="{knob:.2}" cy="{center_y:.2}" r="{:.2}" fill="#fff" filter="url(#knobShadow)"/>"##,
            left + 0.04 * em,
            top + 0.04 * em,
            (width - 0.08 * em).max(0.0),
            height - 0.08 * em,
            0.08 * em,
            em * 0.73,
            em * 0.5
        );
        let time_y = top + height + 1.083 * em;
        svg.push_str(&label(
            &elapsed,
            self.timer,
            0.95 * em,
            left,
            time_y,
            width / 2.0,
            700,
            0.0,
            "start",
        ));
        svg.push_str(&label(
            &estimate,
            self.timer,
            0.95 * em,
            left + width,
            time_y,
            width / 2.0,
            700,
            0.0,
            "end",
        ));
        svg.push_str("</g>");
    }

    fn controls(&self, svg: &mut String) {
        let (left, top, width, height) = rect(self.origin, self.scene.controls);
        let em = self.em;
        let mid = left + width * 0.5;
        let center_y = top + height * 0.5;
        let skip_width = (3.08 + 2.0 * 0.115) * em;
        let gap = (width - 2.0 * 1.54 * em - 2.0 * skip_width - height) / 4.0;
        let prev = left + 1.54 * em + gap + skip_width / 2.0;
        let next = 2.0 * mid - prev;
        let ink = &self.palette.ink;
        let _ = write!(
            svg,
            r#"<g id="controls" fill="{ink}"><g fill="none" stroke="{ink}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" opacity=".75">"#
        );
        icon(
            svg,
            left + 0.77 * em,
            center_y,
            em * 1.54,
            r#"<path id="repeat" d="M17 3l3 3-3 3M4 11V9a3 3 0 0 1 3-3h13M7 21l-3-3 3-3M20 13v2a3 3 0 0 1-3 3H4"/>"#,
        );
        icon(
            svg,
            left + width - 0.77 * em,
            center_y,
            em * 1.54,
            r#"<path id="shuffle" d="M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5"/>"#,
        );
        svg.push_str("</g>");
        for (center, path) in [
            (
                prev,
                r#"<path id="previous" opacity=".9" d="M6 5h2.2v14H6zM20 5.5v13L9.5 12z"/>"#,
            ),
            (
                next,
                r#"<path id="next" opacity=".9" d="M15.8 5H18v14h-2.2zM4 5.5v13L14.5 12z"/>"#,
            ),
        ] {
            let _ = write!(
                svg,
                r##"<circle cx="{center:.2}" cy="{center_y:.2}" r="{:.2}" stroke="#fff" stroke-opacity=".9" stroke-width="{:.2}" fill="#fff" fill-opacity=".35"/>"##,
                (skip_width - 0.115 * em) * 0.5,
                0.115 * em
            );
            icon(svg, center, center_y, em * 1.3, path);
        }
        let _ = write!(
            svg,
            r##"<circle cx="{mid:.2}" cy="{center_y:.2}" r="{:.2}" fill="#fff" fill-opacity=".75" stroke="#fff" stroke-width="{:.2}" filter="url(#buttonShadow)"/>"##,
            (height - 0.115 * em) / 2.0,
            0.115 * em
        );
        let play = if self.state["status"] == "singing" {
            r#"<path id="pause" opacity=".85" d="M6 5h4v14H6zM14 5h4v14h-4z"/>"#
        } else {
            r#"<path id="play" opacity=".85" d="M8 5v14l11-7z"/>"#
        };
        icon(svg, mid, center_y, em * 1.7, play);
        svg.push_str("</g>");
    }

    fn footer(&self, svg: &mut String) {
        let em = self.em;
        let (left, top, width, height) = rect(self.origin, self.scene.nav);
        let mid = left + width / 2.0;
        let center_y = top + height / 2.0;
        let sub = &self.palette.sub;
        let _ = write!(svg, r#"<g fill="{sub}"><g id="navigation" opacity=".55">"#);
        for (offset, shape) in [
            (-1.0, r#"<path d="M10 1v10L2 6z"/>"#),
            (0.0, r#"<circle cx="6" cy="6" r="5"/>"#),
            (
                1.0,
                r#"<rect x="1.5" y="1.5" width="9" height="9" rx="1.5"/>"#,
            ),
        ] {
            let _ = write!(
                svg,
                r#"<g transform="translate({:.2} {center_y:.2}) scale({:.5}) translate(-6 -6)">{shape}</g>"#,
                mid + offset * 4.85 * em,
                height / 12.0
            );
        }
        svg.push_str("</g>");
        if let Some(brand) = self.scene.brand {
            let (left, top, width, size) = rect(self.origin, brand);
            let text = field(self.panel, "brandText", "舟粥电台");
            let _ = write!(svg, "<title>{}</title>", escape(text));
            svg.push_str(&label(
                text,
                self.song,
                size,
                left + width / 2.0,
                top + size / 2.0,
                width,
                800,
                0.32 * size,
                "middle",
            ));
        }
        let total = number(self.state, "N", 0.0);
        let ratio = if total > 0.0 {
            (number(self.state, "x", 0.0) / total).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let progress_left = self.origin.0 + 1.215 * em;
        let progress_width = (self.scene.panel.w * UNIT - 2.43 * em).max(0.0);
        let progress_top = self.origin.1 + self.scene.panel.h * UNIT - 0.515 * em;
        let _ = write!(
            svg,
            r##"<rect x="{progress_left:.2}" y="{progress_top:.2}" width="{progress_width:.2}" height="{:.2}" rx="{:.2}" fill="#96A0BE" fill-opacity=".25"/><rect x="{progress_left:.2}" y="{progress_top:.2}" width="{:.2}" height="{:.2}" rx="{:.2}" fill="{}"/></g>"##,
            0.14 * em,
            0.10 * em,
            progress_width * ratio,
            0.14 * em,
            0.1 * em,
            self.palette.accent
        );
    }

    fn rows(&self, svg: &mut String) {
        let queue = visible_queue(self.panel, self.state);
        let limit = queue_limit(self.panel);
        let visible = queue.len().min(limit);
        let start = self.origin.1 + self.scene.rows_origin_y * UNIT;
        if visible == 0 || start >= STAGE_H {
            return;
        }
        // History can push the rows down. Fit the complete window below the panel.
        let natural_pitch = (self.scene.row_height + self.scene.row_gap) * UNIT;
        let fit = ((STAGE_H - start) / (natural_pitch * visible as f32)).min(1.0);
        let em = self.em * fit;
        let width = self.scene.panel.w * UNIT;
        let left = self.origin.0;
        let height = self.scene.row_height * UNIT * fit;
        let pitch = natural_pitch * fit;
        let overflow = queue.len() - visible;
        let (skip, shift) = queue_offset(overflow, self.time("wallMs"));
        let fixed = if overflow > 0 { 2 } else { visible };
        let first = fixed + skip;
        let end = visible + skip + usize::from(shift > 0.0);
        let Palette {
            paper,
            ink,
            sub,
            accent,
            opacity,
            ..
        } = &self.palette;
        for index in (0..fixed).chain(first..end) {
            let item = &queue[index];
            if index == first {
                // Clip the moving shadows halfway through the gap below the pinned rows.
                let y = start + fixed as f32 * pitch - (pitch - height) * 0.5;
                let clip_height = (visible - fixed) as f32 * pitch;
                let _ = write!(
                    svg,
                    r#"<defs><clipPath id="queueClip"><rect width="{STAGE_W}" y="{y:.2}" height="{clip_height:.2}"/></clipPath></defs><g clip-path="url(#queueClip)">"#
                );
            }
            let slot = if index < fixed {
                index as f32
            } else {
                (index - skip) as f32 - shift
            };
            let top = start + pitch * slot;
            let fade = (slot + 1.0 - fixed as f32).min(visible as f32 - slot);
            let fading = index >= fixed && fade < 1.0;
            if fading {
                let _ = write!(svg, r#"<g opacity="{fade:.4}">"#);
            }
            let highlighted = index == 0;
            let (bg, alpha, fg, secondary) = if highlighted {
                (accent, 1.0, "#fff", "#fff")
            } else {
                (paper, opacity * 0.9, ink.as_str(), sub.as_str())
            };
            let title = item_title(item);
            let nick = requester(item);
            let center = top + height * 0.5;
            let number = (index + usize::from(!self.performing())).to_string();
            let num_width = measure(&number, self.timer, 0.85 * em, 700, 0.0).max(1.19 * em);
            let num_end = left + 0.88 * em + num_width;
            let title_start = num_end + 0.6 * em;
            let end = left + width - 0.88 * em;
            let nick_width = measure(nick, self.song, 0.9 * em, 700, 0.0).min(width * 0.35);
            let available = (end - title_start - nick_width - 0.6 * em).max(0.0);
            let _ = write!(
                svg,
                r##"<g id="row-{index}" fill="{fg}"><title>{}</title><rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" rx="{:.2}" fill="{bg}" fill-opacity="{alpha:.3}" stroke="#fff" stroke-opacity=".7" stroke-width="{:.2}" filter="url(#rowShadow)"/>"##,
                escape(&title),
                left + 0.04 * em,
                top + 0.04 * em,
                width - 0.08 * em,
                height - 0.08 * em,
                0.86 * em,
                0.08 * em
            );
            svg.push_str(&label(
                &title,
                self.song,
                1.05 * em,
                title_start,
                center,
                available,
                800,
                0.0,
                "start",
            ));
            let _ = write!(
                svg,
                r#"<g fill="{secondary}" opacity="{}">"#,
                if highlighted { 0.85 } else { 1.0 }
            );
            if highlighted && self.performing() {
                icon(
                    svg,
                    num_end - 0.4 * em,
                    center,
                    0.85 * em,
                    r#"<path d="M3 2v20l18-10z"/>"#,
                );
            } else {
                svg.push_str(&label(
                    &number,
                    self.timer,
                    0.85 * em,
                    num_end,
                    center,
                    num_width + 0.1,
                    700,
                    0.0,
                    "end",
                ));
            }
            if !nick.is_empty() {
                svg.push_str(&label(
                    nick,
                    self.song,
                    0.9 * em,
                    end,
                    center,
                    nick_width + 0.1,
                    700,
                    0.0,
                    "end",
                ));
            }
            svg.push_str("</g></g>");
            if fading {
                svg.push_str("</g>");
            }
        }
        if overflow > 0 {
            svg.push_str("</g>");
        }
    }

    fn history(&self, svg: &mut String) {
        if self.panel["showHistory"] != true {
            return;
        }
        let Some(items) = self.state["sung"].as_array() else {
            return;
        };
        let em = self.em;
        let after = self.scene.brand.unwrap_or(self.scene.nav);
        let (left, top, width, height) = rect(self.origin, after);
        let mut cursor = top + height + 0.92 * em;
        let colors = [
            &self.palette.accent,
            &self.palette.second,
            &self.palette.third,
        ];
        for (index, item) in items.iter().rev().take(self.history_limit()).enumerate() {
            let number = items.len() - index;
            let nick = requester(item);
            let full_height = (2.85 + if nick.is_empty() { 0.0 } else { 0.85 }) * em;
            let title_left = left + 3.173 * em;
            let available = (width - 4.333 * em).max(0.0);
            let _ = write!(
                svg,
                r##"<rect x="{left:.2}" y="{cursor:.2}" width="{width:.2}" height="{full_height:.2}" rx="{:.2}" fill="{}" fill-opacity="{:.3}" stroke="#fff" stroke-opacity=".65" stroke-width="{:.2}" filter="url(#rowShadow)"/><rect x="{left:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="{}"/>"##,
                0.92 * em,
                self.palette.paper,
                self.palette.opacity * 0.88,
                0.08 * em,
                cursor + 0.85 * em,
                0.38 * em,
                full_height - 1.7 * em,
                colors[number % 3]
            );
            svg.push_str(&label(
                &item_title(item),
                self.song,
                1.15 * em,
                title_left,
                cursor + 1.425 * em,
                available,
                900,
                0.0,
                "start",
            ));
            let _ = write!(svg, r#"<g fill="{}">"#, self.palette.sub);
            svg.push_str(&label(
                &number.to_string(),
                self.timer,
                0.85 * em,
                title_left - 0.77 * em,
                cursor + full_height / 2.0,
                1.173 * em,
                700,
                0.0,
                "end",
            ));
            if !nick.is_empty() {
                svg.push_str(&label(
                    &format!("{nick} 点"),
                    self.song,
                    0.85 * em,
                    title_left,
                    cursor + 2.425 * em,
                    available,
                    700,
                    0.0,
                    "start",
                ));
            }
            svg.push_str("</g>");
            cursor += full_height + 0.46 * em;
        }
    }
    fn artwork(&self, svg: &mut String, cover: Option<&str>) {
        let Some(art) = self.scene.art else {
            return;
        };
        let (left, top, width, height) = rect(self.origin, art);
        if width <= 0.0 {
            return;
        }
        let em = self.em;
        let center_x = left + width / 2.0;
        let center_y = top + height / 2.0;
        let elapsed = self.time("songMs").max(0) as f32 / 1000.0;
        let _ = write!(
            svg,
            r##"<rect x="{left:.2}" y="{top:.2}" width="{width:.2}" height="{height:.2}" rx="{:.2}" fill="url(#art)" stroke="#fff" stroke-width="{:.2}" stroke-opacity=".65" filter="url(#artShadow)"/>"##,
            1.4 * em,
            0.08 * em
        );
        if self.panel["artMode"] == "wave" {
            if self.state["status"] == "singing" {
                let phase = elapsed * 2.1;
                let bar = width / (30.0 * 1.9);
                for index in 0..30 {
                    let step = index as f32;
                    let amount = ((phase * 2.0 + step * 0.45).sin() * 0.5 + 0.5) * 0.55
                        + ((phase * 3.3 + step * 0.9 + 1.0).sin() * 0.5 + 0.5) * 0.45;
                    let envelope = ((step + 0.5) / 30.0 * std::f32::consts::PI).sin();
                    let half = height * 0.22 * amount * (0.4 + envelope);
                    let _ = write!(
                        svg,
                        r##"<rect x="{:.2}" y="{:.2}" width="{bar:.2}" height="{:.2}" rx="{:.2}" fill="#fff" opacity=".9"/>"##,
                        left + (step * 1.9 + 0.45) * bar,
                        center_y - half,
                        2.0 * half,
                        bar / 2.0
                    );
                }
                let _ = write!(
                    svg,
                    r##"<path d="M{:.2} {center_y:.2}h{:.2}" stroke="#fff" stroke-width="2" opacity=".5"/>"##,
                    left + 0.1 * width,
                    0.8 * width
                );
            }
        } else {
            let angle = (elapsed * 30.0) % 360.0;
            disc::paint(svg, self, center_x, center_y, width * 0.41, angle, cover);
        }
        let number = format!("No.{}", self.state["x"].as_i64().unwrap_or(0));
        let size = em * 0.85;
        let badge_width = measure(&number, self.timer, size, 700, 0.0) + 1.54 * size;
        let _ = write!(
            svg,
            r##"<rect x="{:.2}" y="{:.2}" width="{badge_width:.2}" height="{:.2}" rx="{size:.2}" fill="#fff" fill-opacity=".62"/>"##,
            left + 0.92 * size,
            top + 0.92 * size,
            1.66 * size
        );
        svg.push_str(&label(
            &number,
            self.timer,
            size,
            left + 0.92 * size + badge_width * 0.5,
            top + 1.75 * size,
            badge_width,
            700,
            0.0,
            "middle",
        ));
    }

    fn pending(&self, svg: &mut String) {
        let count = self.state["pending"].as_array().map_or(0, Vec::len);
        if count == 0 || !self.live() {
            return;
        }
        let text = format!("待确认 {count}");
        let size = 0.85 * self.em;
        let width = measure(&text, self.song, size, 700, 0.0) + 2.14 * size;
        let left = self.origin.0 + self.scene.panel.w * UNIT - width - size - 0.115 * self.em;
        let top = self.origin.1 + 3.2 * size + 0.115 * self.em;
        let _ = write!(
            svg,
            r##"<g id="pending" fill="#fff"><rect x="{left:.2}" y="{top:.2}" width="{width:.2}" height="{:.2}" rx="{size:.2}" fill="#ff6fae" stroke="#fff" stroke-width="{:.2}" filter="url(#buttonShadow)"/>"##,
            1.89 * size,
            0.17 * size
        );
        svg.push_str(&label(
            &text,
            self.song,
            size,
            left + 0.5 * width,
            top + 0.92 * size,
            width,
            700,
            0.0,
            "middle",
        ));
        svg.push_str("</g>");
    }
}

fn icon(svg: &mut String, center_x: f32, center_y: f32, size: f32, content: &str) {
    let _ = write!(
        svg,
        r#"<g transform="translate({center_x:.2} {center_y:.2}) scale({:.6}) translate(-12 -12)">{content}</g>"#,
        size / 24.0
    );
}

pub fn render_walkman_svg(layout: &Value, state: &Value, timers: &Value) -> String {
    render_with_cover(layout, state, timers, None)
}

pub fn render_with_cover(
    layout: &Value,
    state: &Value,
    timers: &Value,
    cover: Option<&str>,
) -> String {
    render_with_cover_sized(layout, state, timers, cover, 1080, 1920)
}

pub fn render_with_cover_sized(
    layout: &Value,
    state: &Value,
    timers: &Value,
    cover: Option<&str>,
    width: u32,
    height: u32,
) -> String {
    render_svg(layout, state, timers, cover, width, height, None)
}

pub fn render_with_cover_external_assets(
    layout: &Value,
    state: &Value,
    timers: &Value,
    cover: Option<&str>,
    deco_base_url: &str,
) -> String {
    render_svg(
        layout,
        state,
        timers,
        cover,
        1080,
        1920,
        Some(deco_base_url),
    )
}

fn render_svg(
    layout: &Value,
    state: &Value,
    timers: &Value,
    cover: Option<&str>,
    width: u32,
    height: u32,
    deco_base_url: Option<&str>,
) -> String {
    let panel = &layout["panel"];
    let scene = build_walkman_scene(layout, state);
    let painter = Painter {
        origin: (scene.panel.x * UNIT, scene.panel.y * (STAGE_H / 100.0)),
        em: scene.font_em * UNIT,
        scene,
        panel,
        state,
        timers,
        palette: Palette::new(panel),
        song: field(panel, "songFont", "站酷快乐体"),
        timer: field(panel, "timerFont", "得意黑"),
    };
    let mut svg = String::with_capacity(32768);
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}" height="{height}" viewBox="0 0 1080 1920"><g id="walkman" fill="{}" data-song-font="{}" data-timer-font="{}">"#,
        painter.palette.ink,
        escape(painter.song),
        escape(painter.timer)
    );
    let time = timers["nowMs"]
        .as_i64()
        .unwrap_or_else(|| painter.time("wallMs"));
    svg.push_str(&render_ambient(layout, time));
    painter.panel_background(&mut svg);
    painter.ribbon(&mut svg);
    painter.status(&mut svg);
    let cover = cover.filter(|uri| {
        !field(panel, "artImage", "").is_empty()
            && uri.starts_with("data:image/png;base64,")
            && !uri.contains(['"', '<', '>', '&'])
    });
    painter.artwork(&mut svg, cover);
    painter.metadata(&mut svg);
    painter.progress(&mut svg);
    painter.controls(&mut svg);
    painter.footer(&mut svg);
    painter.history(&mut svg);
    painter.pending(&mut svg);
    svg.push_str(&render_panel_decos(
        panel,
        painter.origin,
        painter.scene.panel.w * UNIT,
        painter.scene.panel.h * UNIT,
        &painter.palette.accent,
        &painter.palette.paper,
        time,
    ));
    svg.push_str("</g>");
    painter.rows(&mut svg);
    svg.push_str("</g>");
    svg.push_str(&render_decos(layout, deco_base_url));
    reveal::paint(&mut svg, layout, &painter, time);
    svg.push_str("</svg>");
    svg
}

fn render_panel_decos(
    panel: &Value,
    origin: (f32, f32),
    width: f32,
    height: f32,
    accent: &str,
    paper: &str,
    time: i64,
) -> String {
    let Some(decos) = panel.get("decos") else {
        return String::new();
    };
    let mut out = String::with_capacity(512);
    if decos["star"] == true {
        let em = 1.85 * UNIT * number(panel, "scale", 1.0).clamp(0.5, 2.2);
        let phase = time.rem_euclid(2500) as f32 / 1250.0;
        let step = phase.min(2.0 - phase);
        let eased = (1.0 - (std::f32::consts::PI * step * 2.0).cos()) * 0.5;
        let (opacity, scale, angle) = if step < 0.5 {
            (0.6 + 0.4 * eased, 0.86 + 0.42 * eased, -8.0 + 14.0 * eased)
        } else {
            (0.82 + 0.18 * eased, 1.02 + 0.26 * eased, 12.0 - 6.0 * eased)
        };
        let _ = write!(
            out,
            r##"<g id="twinkle" transform="translate({:.2} {:.2}) rotate({angle:.2}) scale({:.3})" opacity="{opacity:.3}"><path fill="#ff6fa8" stroke="#fff" stroke-width=".045" d="M0 -1 Q.1 -.1 1 0 Q.1 .1 0 1 Q-.1 .1 -1 0 Q-.1 -.1 0 -1Z"/></g>"##,
            origin.0 + 3.09 * em,
            origin.1 + 8.34 * em,
            0.875 * em * scale
        );
    }
    if decos
        .get("ticket")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let cy = origin.1 + height * 0.5;
        let _ = write!(
            out,
            r#"<circle cx="{x:.2}" cy="{cy:.2}" r="{r:.2}" fill="{paper}"/><circle cx="{x:.2}" cy="{cy:.2}" r="{r2:.2}" fill="none" stroke="{accent}" stroke-width="2" stroke-dasharray="5 5" opacity=".75"/>"#,
            x = origin.0,
            cy = cy,
            r = (height * 0.055).max(10.0),
            r2 = (height * 0.043).max(8.0),
            paper = paper,
            accent = accent,
        );
    }
    if decos.get("ring").and_then(Value::as_bool).unwrap_or(false) {
        let _ = write!(
            out,
            r#"<rect x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}" rx="{r:.2}" fill="none" stroke="{accent}" stroke-width="{stroke:.2}" stroke-dasharray="12 8" opacity=".85"/>"#,
            x = origin.0 + 2.0,
            y = origin.1 + 2.0,
            w = width - 4.0,
            h = height - 4.0,
            r = (height * 0.11).min(width * 0.2),
            stroke = (height * 0.015).max(2.0),
            accent = accent,
        );
    }
    out
}

fn render_ambient(layout: &Value, now: i64) -> String {
    let ambient = &layout["ambient"];
    if ambient["on"] != true {
        return String::new();
    }
    let shape = match field(ambient, "kind", "snow") {
        "sakura" => {
            r##"<ellipse rx=".55" ry=".35" fill="#ffb7d2" opacity=".9"/><ellipse cx=".2" rx=".25" ry=".18" fill="#ff8cb4" opacity=".6"/>"##
        }
        "heart" => {
            r##"<path d="M0 3 C-5 -2 -2 -6 0 -2 C2 -6 5 -2 0 3Z" transform="scale(.06)" fill="#ff78aa" opacity=".85"/>"##
        }
        "star" => {
            r##"<path d="M0 -.55L.13 -.18 .52 -.17 .21 .07 .32 .45 0 .22 -.32 .45 -.21 .07 -.52 -.17 -.13 -.18Z" fill="#ffe68c" opacity=".9"/>"##
        }
        _ => r##"<circle r=".5" fill="#fff" opacity=".85"/>"##,
    };
    let count = number(ambient, "density", 40.0).clamp(0.0, 200.0) as usize;
    let seconds = now.max(0) as f64 / 1000.0 * f64::from(number(ambient, "speed", 1.0));
    let mut out = String::with_capacity(count * 128);
    for index in 0..count {
        let base_x = ((index * 71 + 13) % 97) as f64 / 100.0 * f64::from(STAGE_W);
        let base_y = ((index * 43 + 17) % 97) as f64 / 100.0 * f64::from(STAGE_H);
        let top =
            (base_y + seconds * (18.0 + (index % 5) as f64 * 3.0)).rem_euclid(f64::from(STAGE_H));
        let left = base_x + (seconds * (0.25 + (index % 4) as f64 * 0.07)).sin() * 18.0;
        let angle = (seconds * (12.0 + (index % 9) as f64)).rem_euclid(360.0);
        let radius = 8 + index % 6 * 2;
        let _ = write!(
            out,
            r#"<g transform="translate({left:.2} {top:.2}) rotate({angle:.2}) scale({radius})">{shape}</g>"#
        );
    }
    out
}

fn render_decos(layout: &Value, deco_base_url: Option<&str>) -> String {
    let mut out = String::new();
    let Some(decos) = layout["deco"].as_array() else {
        return out;
    };
    out.reserve(decos.len() * 256);
    let base = deco_base_url.map(|base| base.trim_end_matches('/'));
    for deco in decos {
        let kind = field(deco, "img", "");
        let Some(bytes) = deco_bytes(kind) else {
            continue;
        };
        let uri = match base {
            Some(base) => Cow::Owned(format!("{base}/{kind}")),
            None => match deco_data_uri(kind) {
                Some(uri) => Cow::Borrowed(uri),
                None => continue,
            },
        };
        let intrinsic_width = u32::from_be_bytes(bytes[16..20].try_into().unwrap()) as f32;
        let intrinsic_height = u32::from_be_bytes(bytes[20..24].try_into().unwrap()) as f32;
        let width = number(deco, "size", 8.0).max(0.0) * UNIT;
        let height = width * intrinsic_height / intrinsic_width;
        let left = number(deco, "x", 40.0) * UNIT;
        let top = number(deco, "y", 60.0) * (STAGE_H / 100.0);
        let angle = number(deco, "rot", 0.0);
        let opacity = number(deco, "opacity", 1.0).clamp(0.0, 1.0);
        let _ = write!(
            out,
            r#"<g transform="rotate({angle:.2} {:.2} {:.2})" opacity="{opacity:.3}"><image x="{left:.2}" y="{top:.2}" width="{width:.2}" height="{height:.2}" filter="url(#stickerShadow)" xlink:href="{uri}"/></g>"#,
            left + width / 2.0,
            top + height / 2.0
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn live_queue(count: usize) -> Value {
        let queue: Vec<_> = (0..count)
            .map(|i| json!({"itemId":i, "title":format!("曲目{i}"), "nick":"小舟"}))
            .collect();
        json!({"startedAt":1000, "status":"idle", "current":queue.first(), "queue":queue})
    }

    fn row_indices(svg: &str) -> Vec<usize> {
        svg.split(r#"id="row-"#)
            .skip(1)
            .map(|row| row.split_once('"').unwrap().0.parse().unwrap())
            .collect()
    }

    fn attribute(tag: &str, name: &str) -> f32 {
        let (_, value) = tag.split_once(&format!(" {name}=\"")).unwrap();
        value.split_once('"').unwrap().0.parse().unwrap()
    }

    #[test]
    fn ribbon_is_centered_and_the_clock_clears_its_outer_edge() {
        let state = live_queue(0);
        for (width, scale, cover) in [(68, 1.3, false), (52, 1.0, true), (38, 1.65, false)] {
            let layout = json!({"panel":{
                "x":0,"y":0,"w":width,"scale":scale,"showArt":cover,
                "decos":{"ribbon":true,"ribbonText":" 舟舟 Live "}
            }});
            let scene = build_walkman_scene(&layout, &state);
            let svg = render_walkman_svg(&layout, &state, &json!({"wallMs":366_770_000}));
            let ribbon = svg.split_once(r#"id="ribbon""#).unwrap().1;
            let (ribbon, header) = ribbon.split_once(r#"id="status""#).unwrap();
            assert!(ribbon.contains("<title>舟舟 Live</title>"));
            assert!(!ribbon.contains("<text"));
            let inner: f32 = ribbon
                .split_once("M0 ")
                .unwrap()
                .1
                .split_whitespace()
                .next()
                .unwrap()
                .parse()
                .unwrap();
            let outer: f32 = ribbon
                .split_once(" H")
                .unwrap()
                .1
                .split_whitespace()
                .next()
                .unwrap()
                .parse()
                .unwrap();
            let center = (inner + outer) / 4.0;
            let anchor = ribbon
                .split_once(") rotate(-45)")
                .unwrap()
                .0
                .rsplit_once("translate(")
                .unwrap()
                .1;
            for coord in anchor.split_whitespace() {
                assert!((coord.parse::<f32>().unwrap() - center).abs() < 0.01);
            }
            assert!(header.contains("101:52:50"));
            let clock_x: f32 = header
                .split_once("translate(")
                .unwrap()
                .1
                .split_whitespace()
                .next()
                .unwrap()
                .parse()
                .unwrap();
            assert!(clock_x + scene.status.y * UNIT > outer + 0.5 * scene.font_em * UNIT);
        }
    }

    #[test]
    fn short_queues_are_static_and_include_the_current_song_once() {
        let layout = json!({"panel":{"showArt":false}});
        for count in 0..=5 {
            let state = live_queue(count);
            assert!(!queue_scroll_active(&layout["panel"], &state));
            let svg = render_walkman_svg(&layout, &state, &json!({"wallMs":3290}));
            assert_eq!(row_indices(&svg), (0..count).collect::<Vec<_>>());
            assert!(!svg.contains("queueClip"));
        }
    }

    #[test]
    fn sixth_song_slides_in_below_two_stationary_rows_and_back() {
        let layout = json!({"panel":{"showArt":false}});
        let mut state = live_queue(6);
        state["queue"][5] = json!({"kind":"blindbox", "value":"惊喜 & 彩蛋", "nick":"小舟"});
        assert!(queue_scroll_active(&layout["panel"], &state));
        let frame = |ms| render_walkman_svg(&layout, &state, &json!({"wallMs":ms, "songMs":0}));
        let start = frame(2980);
        let middle = frame(3290);
        let bottom = frame(3600);
        assert_eq!(row_indices(&start), [0, 1, 2, 3, 4]);
        assert_eq!(row_indices(&middle), [0, 1, 2, 3, 4, 5]);
        assert_eq!(row_indices(&bottom), [0, 1, 3, 4, 5]);
        assert!(bottom.contains("盲盒 · 惊喜 &amp; 彩蛋"));
        assert_eq!(middle.matches(r#"<g opacity="0.5000">"#).count(), 2);
        let rows = |svg: &str| svg.split_once(r#"<g id="row-0""#).unwrap().1.to_owned();
        assert_eq!(rows(&start), rows(&frame(7200)));
        assert_eq!(rows(&middle), rows(&frame(6890)));
        let row_y = |svg: &str, index| {
            let id = format!(r#"id="row-{index}""#);
            attribute(svg.split_once(&id).unwrap().1, "y")
        };
        for index in [0, 1] {
            assert_eq!(row_y(&start, index), row_y(&middle, index));
            assert_eq!(row_y(&start, index), row_y(&bottom, index));
        }
        let halfway = (row_y(&start, 3) + row_y(&bottom, 3)) * 0.5;
        assert!((row_y(&middle, 3) - halfway).abs() < 0.02);
        let (pinned, moving) = middle.split_once(r#"clip-path="url(#queueClip)""#).unwrap();
        assert_eq!(row_indices(pinned), [0, 1]);
        assert_eq!(row_indices(moving), [2, 3, 4, 5]);
    }

    #[test]
    fn long_queue_turns_around_without_renumbering_or_rendering_offscreen_rows() {
        let state = live_queue(1000);
        let layout = json!({"panel":{"showArt":false,"listCount":12}});
        let frame = |step| {
            let svg = render_walkman_svg(&layout, &state, &json!({"wallMs":step * 3600}));
            row_indices(&svg)
        };
        assert_eq!(frame(994), [0, 1, 996, 997, 998]);
        assert_eq!(frame(995), [0, 1, 997, 998, 999]);
        assert_eq!(frame(996), frame(994));
        assert_eq!(frame(1990), [0, 1, 2, 3, 4]);
        assert_eq!(queue_offset(995, -1), (0, 0.0));
        assert_eq!(queue_offset(995, 3600 + 3290), (1, 0.5));
    }

    #[test]
    fn queue_visibility_limits_and_history_are_independent() {
        let mut state = live_queue(5);
        let mut layout = json!({"panel":{"showArt":false, "listCount":1, "showHistory":true}});
        state["sung"] = json!([{"title":"已唱甲"},{"title":"已唱乙"}]);
        let timers = json!({"wallMs":7200});
        assert!(queue_scroll_active(&layout["panel"], &state));
        let svg = render_walkman_svg(&layout, &state, &timers);
        assert_eq!(row_indices(&svg), [0, 1, 4]);
        assert_eq!(svg.matches("url(#rowShadow)").count(), 4);
        assert_eq!(queue_limit(&json!({"listCount":0})), 5);
        assert_eq!(queue_limit(&json!({"listCount":4})), 4);
        for (key, value) in [("endedAt", json!(2000)), ("startedAt", Value::Null)] {
            let mut inactive = state.clone();
            inactive[key] = value;
            assert!(!queue_scroll_active(&layout["panel"], &inactive));
            assert!(row_indices(&render_walkman_svg(&layout, &inactive, &timers)).is_empty());
        }
        layout["panel"]["showList"] = json!(false);
        assert!(!queue_scroll_active(&layout["panel"], &state));
        let hidden = render_walkman_svg(&layout, &state, &timers);
        assert!(row_indices(&hidden).is_empty());
        assert_eq!(hidden.matches("url(#rowShadow)").count(), 1);
    }

    #[test]
    fn scroll_clip_fits_below_history_and_inside_the_stage_without_a_clock() {
        let layout = json!({"panel":{"showArt":false,"showHistory":true,"y":65}});
        let mut state = live_queue(6);
        state["sung"] = json!([{"title":"已唱"}]);
        let svg = render_walkman_svg(&layout, &state, &json!({}));
        assert!(!svg.contains("NaN"));
        assert_eq!(row_indices(&svg), [0, 1, 2, 3, 4]);
        let clip = svg.split_once(r#"<clipPath id="queueClip">"#).unwrap().1;
        let second = svg.split_once(r#"id="row-1""#).unwrap().1;
        assert!(attribute(clip, "y") > attribute(second, "y") + attribute(second, "height"));
        assert!(attribute(clip, "y") + attribute(clip, "height") <= STAGE_H);
    }

    #[test]
    fn svg_is_self_contained_and_uses_scene_geometry() {
        let layout = json!({"panel":{"form":"walkman","x":12.9,"y":16.8,"w":68,"scale":1.3,"showArt":false}});
        let state =
            json!({"startedAt":null,"endedAt":null,"status":"idle","queue":[],"current":null});
        let svg = render_walkman_svg(&layout, &state, &json!({"wallMs":0,"songMs":0}));
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("width=\"1080\""));
        assert!(svg.contains("139.32"));
        assert!(svg.contains("未开播"));
    }

    #[test]
    fn svg_honors_original_decorations_and_visibility_flags() {
        let layout = json!({
            "ambient": {"on": false},
            "deco": [{"img": "heart.png", "x": 50, "y": 20, "size": 8}],
            "panel": {
                "form": "walkman", "showCredit": false, "showNext": false,
                "showList": false, "showBrand": false, "showArt": false,
                "songFont": "站酷快乐体", "timerFont": "得意黑"
            }
        });
        let state = json!({
            "startedAt": 1, "endedAt": null, "status": "idle", "queue": [],
            "current": null, "sung": []
        });
        let svg = render_walkman_svg(&layout, &state, &json!({"wallMs": 0, "songMs": 0}));
        assert!(svg.contains("data:image/png;base64"));
        assert!(svg.contains("站酷快乐体"));
        assert!(!svg.contains("接下来"));
        assert!(!svg.contains("舟粥电台"));
    }

    #[test]
    fn sized_render_emits_requested_dimensions_and_preserves_viewbox() {
        let layout = json!({"panel":{"form":"walkman","x":12.9,"y":16.8,"w":68,"scale":1.3,"showArt":false}});
        let state =
            json!({"startedAt":null,"endedAt":null,"status":"idle","queue":[],"current":null});
        let timers = json!({"wallMs":0,"songMs":0});
        let full = render_with_cover(&layout, &state, &timers, None);
        let preview = render_with_cover_sized(&layout, &state, &timers, None, 540, 960);
        assert!(full.contains(r#"width="1080" height="1920" viewBox="0 0 1080 1920""#));
        assert!(preview.contains(r#"width="540" height="960" viewBox="0 0 1080 1920""#));
        assert_eq!(
            preview.replace(
                r#"width="540" height="960""#,
                r#"width="1080" height="1920""#
            ),
            full
        );
    }

    #[test]
    fn external_assets_match_legacy_replace_behavior() {
        let layout = json!({
            "ambient": {"on": false},
            "deco": [
                {"img": "heart.png", "x": 50, "y": 20, "size": 8},
                {"img": "star.png", "x": 10, "y": 80, "size": 4},
                {"img": "crown.png", "x": 30, "y": 40, "size": 6},
                {"img": "note.png", "x": 70, "y": 60, "size": 5}
            ],
            "panel": {"form": "walkman", "showArt": false, "showList": false}
        });
        let state = json!({
            "startedAt": null, "endedAt": null, "status": "idle", "queue": [],
            "current": null, "sung": []
        });
        let timers = json!({"wallMs": 0, "songMs": 0});
        let embedded = render_with_cover(&layout, &state, &timers, None);
        let mut legacy = embedded.clone();
        for name in ["heart.png", "star.png", "crown.png", "note.png"] {
            let uri = deco_data_uri(name).expect("embedded deco uri");
            legacy = legacy.replace(uri, &format!("/deco/{name}"));
        }
        let external = render_with_cover_external_assets(&layout, &state, &timers, None, "/deco");
        assert_eq!(external, legacy);
        assert_eq!(
            render_with_cover_external_assets(&layout, &state, &timers, None, "/deco/"),
            legacy
        );
        assert!(!external.contains("data:image/png;base64"));
        assert!(external.contains(r#"xlink:href="/deco/heart.png""#));
        assert!(embedded.contains("data:image/png;base64"));
    }
}
