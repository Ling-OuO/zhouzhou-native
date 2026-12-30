//! Shared, style-specific scene geometry.
//!
//! The walkman style is intentionally described as a scene model instead of
//! being laid out independently in Slint and in the browser stylesheet. Both
//! adapters consume these values. Coordinates use stage-width units where one
//! unit is one percent of the 9:16 stage width. The panel position keeps the
//! legacy x/y percentages, which are percentages of the stage width/height.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SceneRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WalkmanScene {
    pub style: String,
    pub panel: SceneRect,
    pub status: SceneRect,
    pub art: Option<SceneRect>,
    pub meta: SceneRect,
    pub progress: SceneRect,
    pub controls: SceneRect,
    pub nav: SceneRect,
    pub brand: Option<SceneRect>,
    pub rows_origin_y: f32,
    pub row_height: f32,
    pub row_gap: f32,
    pub font_em: f32,
    pub inner_padding: f32,
}

impl WalkmanScene {
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

fn title_width_em(panel: &Value, state: &Value) -> f32 {
    let title = crate::walkman_svg::current_title(state);
    let family = panel["songFont"]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or("站酷快乐体");
    crate::walkman_fonts::measure(&title, family, 100.0, 900, 2.0) / 100.0
}

fn history_height_em(panel: &Value, state: &Value) -> f32 {
    let limit = panel["listCount"]
        .as_u64()
        .filter(|count| *count > 0)
        .unwrap_or(5)
        .min(12) as usize;
    let items = state["sung"].as_array().map_or(&[][..], Vec::as_slice);
    let mut height = 0.92;
    for (index, item) in items.iter().rev().take(limit).enumerate() {
        let has_nick = item["source"] != "manual"
            && item["nick"].as_str().is_some_and(|nick| !nick.is_empty());
        if index > 0 {
            height += 0.46;
        }
        height += 2.0 * (0.77 + 0.08) + 1.15 + if has_nick { 0.85 } else { 0.0 };
    }
    height
}

/// Build the canonical walkman scene from the committed layout and live view.
/// All sizes are deterministic and independent of the output renderer.
pub fn build_walkman_scene(layout: &Value, view_state: &Value) -> WalkmanScene {
    let panel = layout.get("panel").unwrap_or(&Value::Null);
    let number = |key: &str, fallback: f32| -> f32 {
        panel
            .get(key)
            .and_then(Value::as_f64)
            .map(|value| value as f32)
            .filter(|value| value.is_finite())
            .unwrap_or(fallback)
    };
    let form = panel
        .get("form")
        .and_then(Value::as_str)
        .unwrap_or("walkman");
    let scale = number("scale", 1.0).clamp(0.5, 2.2);
    let panel_x = number("x", 5.0).clamp(0.0, 99.0);
    let panel_y = number("y", 15.0).clamp(0.0, 99.0);
    let panel_w = number("w", 52.0).clamp(10.0, 100.0);
    let show_art = panel
        .get("showArt")
        .and_then(Value::as_bool)
        .unwrap_or(true)
        && form == "walkman";
    let show_credit = panel
        .get("showCredit")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let show_brand = panel
        .get("showBrand")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let show_history = panel
        .get("showHistory")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let em = 1.85 * scale;
    let border = em * 0.115;
    let padding = em * 1.23;
    let inset_x = border + padding;
    let inset_y = border + 0.9 * em;
    let inner_w = (panel_w - 2.0 * inset_x).max(0.0);
    let block = |top: f32, height: f32, margin_x: f32| SceneRect {
        x: inset_x + margin_x,
        y: top,
        w: (inner_w - 2.0 * margin_x).max(0.0),
        h: height,
    };

    let timer_line_height = 1.2;
    let status = block(inset_y, 0.85 * em * (timer_line_height + 0.7), 0.0);
    let status_bottom = status.y + status.h;
    let art = show_art.then_some(block(status_bottom, inner_w, 0.0));
    let (meta_y, title_size) = match art {
        Some(cover) => (cover.y + cover.h + 1.08 * em, 1.77 * em),
        None => (status_bottom + 0.4 * em, 2.5 * em),
    };
    let available = (inner_w - 4.0 * em).max(0.0);
    let title_width = title_width_em(panel, view_state) * title_size;
    let title_scale = if title_width > available + 2.0 / 10.8 {
        ((available / title_width).max(0.62) * 1000.0).round() / 1000.0
    } else {
        1.0
    };
    let credit_h = if show_credit {
        0.96 * em * (0.15 + 1.3)
    } else {
        0.0
    };
    let meta = block(meta_y, title_size * title_scale * 1.35 + credit_h, 0.0);
    let progress = block(meta.y + meta.h + 1.23 * em, 0.31 * em, 0.15 * em);
    let times_h = 0.95 * em * (0.54 + timer_line_height);
    let controls_y = progress.y + progress.h + times_h + 0.92 * em;
    let controls = block(controls_y, 4.3 * em, 0.46 * em);
    let nav = block(controls.y + controls.h + 0.77 * em, 0.85 * em, 0.0);
    let nav_bottom = nav.y + nav.h;
    let brand_em = 0.92 * em;
    let brand = show_brand.then_some(block(nav_bottom + 0.6 * brand_em, brand_em, 0.0));
    let mut content_bottom = brand.map_or(nav_bottom, |line| line.y + line.h);
    if show_history {
        content_bottom += history_height_em(panel, view_state) * em;
    } else if !show_brand {
        content_bottom += 0.3 * em;
    }
    let panel_h = content_bottom + inset_y;
    let panel_rect = SceneRect {
        x: panel_x,
        y: panel_y,
        w: panel_w,
        h: panel_h,
    };
    let stage_aspect = 16.0 / 9.0;
    let rows_top_percent = panel_y + panel_h / stage_aspect + 0.8;
    let rows_origin_y = ((rows_top_percent * 100.0).round() / 100.0 - panel_y) * stage_aspect;
    let row_height = em * (2.3 + 2.0 * 0.08);
    let row_gap = em * 0.5;
    WalkmanScene {
        style: "walkman".to_string(),
        panel: panel_rect,
        status,
        art,
        meta,
        progress,
        controls,
        nav,
        brand,
        rows_origin_y,
        row_height,
        row_gap,
        font_em: em,
        inner_padding: padding,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_art_geometry_matches_the_2560_by_1305_overlay() {
        let layout = json!({"panel": {
            "form":"walkman", "x":5, "y":15, "w":68, "scale":1.3, "showArt":false,
            "showCredit":true, "showBrand":true, "showList":true, "showNext":true
        }});
        let scene = build_walkman_scene(&layout, &json!({"queue":[]}));
        let unit = 1305.0 * 9.0 / 16.0 / 100.0;
        let left = (2560.0 - 100.0 * unit) / 2.0 + scene.panel.x * unit;
        let top = 1305.0 * scene.panel.y / 100.0;
        let center_y = |rect: SceneRect| top + (rect.y + rect.h / 2.0) * unit;
        let near = |actual: f32, expected: f32| {
            assert!((actual - expected).abs() < 1.5, "{actual} vs {expected}");
        };
        let meta = scene.meta;
        let track = scene.progress;
        let em = scene.font_em;
        near(left, 950.0);
        near(top, 196.0);
        near(scene.panel.w * unit, 499.0);
        near(scene.panel.h * unit, 358.0);
        near(left + (meta.x + meta.w / 2.0) * unit, 1199.0);
        near(top + (meta.y + 2.5 * 1.35 * em / 2.0) * unit, 280.0);
        near(left + (meta.x + meta.w - 0.7 * em) * unit, 1412.0);
        near(center_y(meta), 291.0);
        near(left + track.x * unit, 976.0);
        near(left + (track.x + track.w) * unit, 1422.0);
        near(center_y(track), 358.0);
        near(top + (track.y + track.h + 0.95 * 1.14 * em) * unit, 380.0);
        near(left + (scene.controls.x + 0.77 * em) * unit, 995.0);
        near(center_y(scene.controls), 444.0);
        near(center_y(scene.nav), 502.0);
        near(center_y(scene.brand.unwrap()), 529.0);
        let gap_px = (scene.rows_origin_y - scene.panel.h) * unit;
        assert!((gap_px - 1305.0 * 0.008).abs() < 0.07);
        assert!((scene.row_height / em - 2.46).abs() < 0.001);
        assert_eq!(scene.row_gap, 0.5 * em);
    }

    #[test]
    fn only_in_flow_blocks_adjust_card_height() {
        let mut layout = json!({"panel":{"showArt":false,"showNext":true,"showList":true}});
        let state = json!({"queue":[{"itemId":"a"},{"itemId":"b"}]});
        let base = build_walkman_scene(&layout, &state);
        layout["panel"]["showNext"] = json!(false);
        layout["panel"]["showList"] = json!(false);
        assert_eq!(base, build_walkman_scene(&layout, &json!({"queue":[]})));

        layout["panel"]["showCredit"] = json!(false);
        let compact = build_walkman_scene(&layout, &state);
        let credit = 0.96 * (0.15 + 1.3) * base.font_em;
        assert!((base.panel.h - compact.panel.h - credit).abs() < 0.001);
        assert_eq!(base.meta.y, compact.meta.y);
        layout["panel"]["showBrand"] = json!(false);
        let plain = build_walkman_scene(&layout, &state);
        assert!(plain.brand.is_none());
        assert_eq!(plain.nav, compact.nav);
        let bottom = plain.nav.y + plain.nav.h + (0.3 + 0.9 + 0.115) * plain.font_em;
        assert!((plain.panel.h - bottom).abs() < 0.001);
    }

    #[test]
    fn title_scale_is_bounded_and_history_moves_the_external_rows() {
        let mut layout = json!({"panel":{"w":68,"scale":1.3,"showArt":false,"showCredit":false}});
        let state = json!({"current":{"title":"一二三四五六七八九十一二三四五六七八九十"},
            "sung":[{"title":"旧歌","nick":"听众"}]});
        let base = build_walkman_scene(&layout, &state);
        assert!((base.meta.h / base.font_em - 2.5 * 0.62 * 1.35).abs() < 0.001);
        layout["panel"]["showHistory"] = json!(true);
        let history = build_walkman_scene(&layout, &state);
        assert_eq!(base.brand, history.brand);
        assert!(history.panel.h > base.panel.h);
        assert!(history.rows_origin_y > history.panel.h);
    }

    #[test]
    fn walkman_scene_is_deterministic_and_preserves_aspect_relationships() {
        let layout = json!({"panel":{"form":"walkman","x":14.5,"y":22.3,"w":68,"scale":1.3,"showArt":false,"showNext":true,"showBrand":true}});
        let state = json!({"queue":[{"itemId":"q1"},{"itemId":"q2"}]});
        let scene = build_walkman_scene(&layout, &state);
        assert_eq!(scene.style, "walkman");
        assert_eq!(scene.panel.x, 14.5);
        assert_eq!(scene.panel.y, 22.3);
        assert_eq!(scene.panel.w, 68.0);
        assert!(scene.panel.h > scene.meta.h);
        assert!(scene.progress.y > scene.meta.y);
        assert!(scene.brand.is_some());
    }

    #[test]
    fn art_changes_only_the_art_dependent_geometry() {
        let base = json!({"panel":{"form":"walkman","w":68,"scale":1,"showArt":false}});
        let mut with_art = base.clone();
        with_art["panel"]["showArt"] = json!(true);
        let state = json!({"queue":[]});
        let without = build_walkman_scene(&base, &state);
        let with = build_walkman_scene(&with_art, &state);
        assert!(without.art.is_none());
        assert!(with.art.is_some());
        assert!(with.panel.h > without.panel.h);
        assert_eq!(without.status, with.status);
        if let Some(brand) = without.brand {
            assert!(brand.y + brand.h <= without.panel.h + 0.01);
        }
    }
}
