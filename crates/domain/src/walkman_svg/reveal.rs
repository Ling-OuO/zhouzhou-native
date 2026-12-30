use std::fmt::Write;

use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

use super::{escape, field, label, measure, number, theme_colors, Painter, STAGE_H, UNIT};
use crate::js;

fn easing(progress: f32, first: (f32, f32), second: (f32, f32)) -> f32 {
    if progress <= 0.0 || progress >= 1.0 {
        return progress.clamp(0.0, 1.0);
    }
    let cubic = |time: f32, start: f32, end: f32| {
        let rest = 1.0 - time;
        time * (3.0 * rest * (rest * start + time * end) + time * time)
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..16 {
        let mid = (low + high) / 2.0;
        if cubic(mid, first.0, second.0) < progress {
            low = mid;
        } else {
            high = mid;
        }
    }
    cubic((low + high) / 2.0, first.1, second.1)
}

fn message(state: &Value, elapsed: i64) -> (&'static str, String) {
    let reveal = &state["reveal"];
    let mode = field(&state["settings"], "revealMode", "micro-roll");
    if mode == "micro-roll" && elapsed < 1000 {
        if let Some(roll) = reveal["roll"].as_array().filter(|roll| roll.len() > 1) {
            let index = (elapsed / 250) as usize % (roll.len() - 1);
            let candidate = js::string(roll.get(index));
            return ("reveal-roll", format!("✦ {candidate} ✦"));
        }
    }
    let title = field(reveal, "title", "");
    ("reveal-text", format!("抽到了《{title}》"))
}

fn line_height_em(family: &str) -> f32 {
    match family {
        "站酷快乐体" | "站酷小薇体" | "站酷庆科黄油体" => 1.0,
        "得意黑" => 1.2,
        "霞鹜文楷" => 1.184,
        "思源宋体" => 1.437,
        _ => 1.448,
    }
}

fn wrap<'a>(text: &'a str, family: &str, size: f32, width: f32) -> Vec<&'a str> {
    let mut words = text.split_word_bound_indices().peekable();
    let mut lines = Vec::new();
    let mut line_start = 0;
    let mut line_width = 0.0;
    while let Some((start, word)) = words.next() {
        let mut end = start + word.len();
        while let Some(&(offset, next)) = words.peek() {
            if !text[start..end].ends_with(['《', '（', '「', '【', '“'])
                && !next.starts_with(['》', '）', '」', '】', '”', '。', '，', '、', '！', '？'])
            {
                break;
            }
            end = offset + next.len();
            words.next();
        }
        let advance = measure(&text[start..end], family, size, 700, 0.0);
        if start > line_start && word != " " && line_width + advance > width + 0.01 {
            lines.push(text[line_start..start].trim_end());
            line_start = start;
            line_width = 0.0;
        }
        line_width += advance;
    }
    lines.push(text[line_start..].trim_end());
    lines
}

fn paint_line(svg: &mut String, text: &str, family: &str, size: f32, center_y: f32) {
    let mut left = -measure(text, family, size, 700, 0.0) / 2.0;
    for (index, part) in text.split('✦').enumerate() {
        if index > 0 {
            let advance = measure("✦", family, size, 700, 0.0);
            let center_x = left + advance / 2.0;
            let _ = write!(
                svg,
                r#"<path transform="translate({center_x:.3} {center_y:.3}) scale({size:.3})" d="M0 -.4Q.055 -.055 .4 0Q.055 .055 0 .4Q-.055 .055 -.4 0Q-.055 -.055 0 -.4Z"/>"#
            );
            left += advance;
        }
        if !part.is_empty() {
            svg.push_str(&label(
                part,
                family,
                size,
                left,
                center_y,
                f32::INFINITY,
                700,
                0.0,
                "start",
            ));
            left += measure(part, family, size, 700, 0.0);
        }
    }
}

pub(super) fn paint(svg: &mut String, layout: &Value, painter: &Painter<'_>, now: i64) {
    let state = painter.state;
    let Some(elapsed) = state["reveal"]["at"]
        .as_i64()
        .and_then(|start| now.checked_sub(start))
    else {
        return;
    };
    let seconds = js::optional_number(state["settings"].get("revealSeconds")).unwrap_or(3.0);
    let remaining = seconds * 1000.0 - elapsed as f64;
    if elapsed < 0 || remaining <= 0.0 || !remaining.is_finite() {
        return;
    }
    let fade = easing(1.0 - remaining as f32 / 400.0, (0.25, 0.1), (0.25, 1.0));
    let (id, message) = message(state, elapsed);
    let pop = if id == "reveal-roll" {
        easing(elapsed as f32 / 250.0, (0.0, 0.0), (0.58, 1.0))
    } else {
        1.0
    };
    let reveal = &layout["reveal"];
    let family = field(reveal, "font", "Microsoft YaHei");
    let size = number(reveal, "size", 8.0) * UNIT;
    let left = number(reveal, "x", 10.0) * UNIT;
    let top = number(reveal, "y", 52.0) * STAGE_H / 100.0 - 0.3 * size * fade;
    let border = 0.08 * size;
    let inset = 0.9 * size + border;
    let width = (number(reveal, "w", 80.0) * UNIT).max(2.0 * inset);
    if size <= 0.0
        || ![size, left, top, width]
            .iter()
            .all(|value| value.is_finite())
    {
        return;
    }
    let message = message
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let lines = wrap(&message, family, size, width - 2.0 * inset);
    let line_height = line_height_em(family) * size;
    let text_height = line_height * lines.len() as f32;
    let height = text_height + (0.35 + 0.4) * size + 2.0 * border;
    let center_x = width / 2.0;
    let center_y = border + 0.35 * size + text_height / 2.0;
    let radius = size.min(width / 2.0).min(height / 2.0);
    let (paper, ink, _, _) = theme_colors(painter.panel);
    let _ = write!(
        svg,
        r##"<g id="reveal" transform="translate({left:.2} {top:.2})" opacity="{:.4}" fill="{ink}" data-font="{}">
<title>{}</title>
<defs><filter id="revealShadow" filterUnits="userSpaceOnUse" x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" color-interpolation-filters="sRGB"><feDropShadow dx="0" dy="{:.3}" stdDeviation="{size:.3}" flood-color="#463246" flood-opacity=".2"/></filter></defs>
<rect width="{width:.2}" height="{height:.2}" rx="{radius:.2}" fill="{paper}" fill-opacity=".9" filter="url(#revealShadow)"/>
<rect x="{:.3}" y="{:.3}" width="{:.2}" height="{:.2}" rx="{:.2}" fill="none" stroke="#fff" stroke-opacity=".9" stroke-width="{border:.3}"/>
<g id="{id}" transform="translate({center_x:.3} {center_y:.3}) scale({:.4})" opacity="{pop:.4}">"##,
        1.0 - fade,
        escape(family),
        escape(&message),
        -3.0 * size,
        -2.2 * size,
        width + 6.0 * size,
        height + 6.0 * size,
        0.8 * size,
        border / 2.0,
        border / 2.0,
        width - border,
        height - border,
        radius - border / 2.0,
        0.8 + pop * 0.2,
    );
    for (index, line) in lines.iter().enumerate() {
        let line_y = (index as f32 + 0.5) * line_height - text_height / 2.0;
        paint_line(svg, line, family, size, line_y);
    }
    svg.push_str("</g></g>");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_walkman_svg;
    use serde_json::json;

    const START: i64 = 1_786_000_000_000;

    fn frame(layout: &Value, state: &Value, elapsed: i64) -> String {
        let timers = json!({"nowMs": START + elapsed, "wallMs": 25});
        let svg = render_walkman_svg(layout, state, &timers);
        svg.split_once(r#"<g id="reveal" "#)
            .map_or_else(String::new, |(_, reveal)| reveal.to_owned())
    }

    #[test]
    fn micro_roll_excludes_the_winner_and_pops_only_once() {
        let state = json!({"reveal":{"at":START,"roll":["甲","乙","丙"],"title":"丙"}});
        let layout = json!({});
        let start = frame(&layout, &state, 0);
        assert!(start.contains(r#"scale(0.8000)" opacity="0.0000""#));
        for (elapsed, title) in [(249, "甲"), (250, "乙"), (500, "甲"), (999, "乙")] {
            let svg = frame(&layout, &state, elapsed);
            assert!(svg.contains(&format!("<title>✦ {title} ✦</title>")));
            assert_eq!(svg.matches("M0 -.4Q").count(), 2);
            assert!(!svg.contains('丙'));
        }
        let result = frame(&layout, &state, 1000);
        assert!(result.contains("<title>抽到了《丙》</title>"));
        assert!(!result.contains("reveal-roll"));
    }

    #[test]
    fn reveal_follows_epoch_time_and_eases_up_during_the_final_400ms() {
        let layout = json!({});
        let state = json!({"reveal":{"at":START,"roll":["结果"],"title":"结果"}});
        assert!(frame(&layout, &json!({}), 0).is_empty());
        assert!(frame(&layout, &state, -1).is_empty());
        assert!(frame(&layout, &state, 0).contains("抽到了《结果》"));
        assert!(frame(&layout, &state, 2600)
            .starts_with(r#"transform="translate(108.00 998.40)" opacity="1.0000""#));
        assert!(frame(&layout, &state, 2800)
            .starts_with(r#"transform="translate(108.00 977.60)" opacity="0.1976""#));
        assert!(frame(&layout, &state, 3000).is_empty());
    }

    #[test]
    fn direct_reveal_uses_its_own_layout_outlined_font_and_theme() {
        let layout = json!({
            "panel":{"theme":"mint","scale":1.3},
            "reveal":{"x":5,"y":25,"w":70,"size":5,"font":"站酷快乐体"}
        });
        let mut state = json!({
            "settings":{"revealSeconds":"1.5","revealMode":"fade"},
            "reveal":{"at":START,"roll":["候选","舟粥"],"title":"舟粥"}
        });
        let svg = frame(&layout, &state, 0);
        assert!(svg.contains("translate(54.00 480.00)"));
        assert!(svg.contains(r#"width="756.00" height="103.14""#));
        assert!(svg.contains("#E8F4F1") && svg.contains("#4F6862"));
        assert!(svg.contains(&label(
            "抽到了《舟粥》",
            "站酷快乐体",
            54.0,
            0.0,
            0.0,
            f32::INFINITY,
            700,
            0.0,
            "middle"
        )));
        assert!(!svg.contains("<text"));
        assert!(frame(&layout, &state, 1500).is_empty());
        state["reveal"]["title"] = json!("<歌名>&");
        let escaped = frame(&layout, &state, 0);
        assert!(escaped.contains("抽到了《&lt;歌名&gt;&amp;》"));
    }

    #[test]
    fn narrow_lines_keep_punctuation_with_the_title() {
        let text = "抽到了《一二三四五六七八》";
        let lines = wrap(text, "思源黑体", 50.0, 200.0);
        assert!(lines.len() > 1);
        assert_eq!(lines.concat(), text);
        for line in lines {
            assert!(!line.starts_with('》') && !line.ends_with('《'));
        }
    }
}
