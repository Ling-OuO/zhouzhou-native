use std::{
    fmt::Write,
    sync::{Arc, Mutex},
};

use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder, Rgb, RgbImage};

use super::{base64, Painter, Palette};

type Colors = [[u8; 3]; 3];

fn rgb(color: &str) -> [u8; 3] {
    let value = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or_default();
    let [_, red, green, blue] = value.to_be_bytes();
    [red, green, blue]
}

fn conic(colors: Colors, turn: f32) -> [u8; 3] {
    let [accent, third, second] = colors;
    let stops = [accent, third, second, [255; 3], accent];
    let (index, fraction) = if turn < 0.58 {
        let position = turn * 3.0 / 0.58;
        let index = (position as usize).min(2);
        (index, position - index as f32)
    } else {
        (3, (turn - 0.58) / 0.42)
    };
    std::array::from_fn(|channel| {
        let start = stops[index][channel] as f32;
        let end = stops[index + 1][channel] as f32;
        (start + (end - start) * fraction).round() as u8
    })
}

fn texture(palette: &Palette) -> Arc<str> {
    const SIDE: u32 = 256;
    static CACHE: Mutex<Vec<(Colors, Arc<str>)>> = Mutex::new(Vec::new());
    let colors = [
        rgb(&palette.accent),
        rgb(&palette.third),
        rgb(&palette.second),
    ];
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((_, uri)) = cache.iter().find(|(key, _)| *key == colors) {
        return Arc::clone(uri);
    }
    let center = (SIDE - 1) as f32 * 0.5;
    let image = RgbImage::from_fn(SIDE, SIDE, |column, row| {
        let angle = (column as f32 - center).atan2(center - row as f32);
        let turn = (angle / std::f32::consts::TAU - 20.0 / 360.0).rem_euclid(1.0);
        Rgb(conic(colors, turn))
    });
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(image.as_raw(), SIDE, SIDE, ExtendedColorType::Rgb8)
        .expect("encode generated RGB disc");
    let uri: Arc<str> = format!("data:image/png;base64,{}", base64(&png)).into();
    if cache.len() >= 8 {
        cache.remove(0);
    }
    cache.push((colors, Arc::clone(&uri)));
    uri
}

pub(super) fn paint(
    svg: &mut String,
    painter: &Painter<'_>,
    center_x: f32,
    center_y: f32,
    radius: f32,
    angle: f32,
    cover_uri: Option<&str>,
) {
    let em = painter.em;
    if radius <= 0.0 || em <= 0.0 || !radius.is_finite() || !em.is_finite() {
        return;
    }
    let palette = &painter.palette;
    let generated;
    let uri = match cover_uri {
        Some(cover) => cover,
        None => {
            generated = texture(palette);
            &generated
        }
    };
    let diameter = 2.0 * radius;
    let frame = diameter / 0.82;
    let edge = -frame / 2.0;
    let hub = 0.24 * radius;
    let spindle = 0.22 * hub;
    let inset = (0.38 * em).min(hub);
    let _ = write!(
        svg,
        r##"<defs>
<clipPath id="discFrame"><rect x="{edge:.3}" y="{edge:.3}" width="{frame:.3}" height="{frame:.3}" rx="{corner:.3}"/></clipPath>
<clipPath id="discClip"><circle r="{radius:.3}"/></clipPath>
<clipPath id="discSpindle"><circle r="{spindle:.3}"/></clipPath>
<linearGradient id="discShine" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#fff" stop-opacity=".42"/><stop offset=".38" stop-color="#fff" stop-opacity="0"/><stop offset=".64" stop-color="#fff" stop-opacity="0"/><stop offset="1" stop-color="#fff" stop-opacity=".18"/></linearGradient>
<radialGradient id="discLight" cx=".2" cy="0" r=".66" gradientTransform="scale(1 .666667)"><stop stop-color="#fff" stop-opacity=".55"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></radialGradient>
<filter id="discHubShadow" x="-80%" y="-80%" width="260%" height="260%" color-interpolation-filters="sRGB"><feDropShadow dx="0" dy="{hub_offset:.3}" stdDeviation="{hub_blur:.3}" flood-color="#463246" flood-opacity=".2"/></filter>
<filter id="discSpindleBlur" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="{pin_blur:.3}"/></filter>
</defs>
<g transform="translate({center_x:.3} {center_y:.3})" clip-path="url(#discFrame)">
<g id="vinyl" transform="rotate({angle:.3})">
<circle r="{radius:.3}" fill="{paper}" stroke="#fff" stroke-opacity=".75" stroke-width="{rim:.3}" filter="url(#discShadow)"/>
<g clip-path="url(#discClip)">
<image x="-{radius:.3}" y="-{radius:.3}" width="{diameter:.3}" height="{diameter:.3}" preserveAspectRatio="xMidYMid slice" xlink:href="{uri}"/>
<g fill="none" stroke="#fff" stroke-opacity=".09" stroke-width="{groove_width:.3}">"##,
        corner = 1.4 * em,
        hub_offset = 0.15 * em,
        hub_blur = 0.3 * em,
        pin_blur = 0.075 * em,
        paper = palette.paper,
        rim = 0.23 * em,
        groove_width = 0.07 * em,
    );
    let mut groove = 0.265 * em;
    while groove < radius + 0.035 * em {
        let _ = write!(svg, r#"<circle r="{groove:.3}"/>"#);
        groove += 0.3 * em;
    }
    let _ = write!(
        svg,
        r##"</g></g>
<circle r="{hub:.3}" fill="{paper}" fill-opacity=".92" filter="url(#discHubShadow)"/>
<circle r="{outer_ring:.3}" fill="none" stroke="#fff" stroke-opacity=".35" stroke-width="{outer_width:.3}"/>
<circle r="{inner_ring:.3}" fill="none" stroke="#fff" stroke-opacity=".85" stroke-width="{inset:.3}"/>
<circle r="{spindle:.3}" fill="{second}"/>
<g clip-path="url(#discSpindle)"><circle cy="{pin_offset:.3}" r="{pin_ring:.3}" fill="none" stroke="#463246" stroke-opacity=".25" stroke-width="{pin_ring:.3}" filter="url(#discSpindleBlur)"/></g>
</g>
<circle r="{radius:.3}" fill="url(#discShine)"/>
<rect x="{edge:.3}" y="{edge:.3}" width="{frame:.3}" height="{frame:.3}" fill="url(#discLight)"/>
</g>"##,
        paper = palette.paper,
        second = palette.second,
        outer_ring = hub + 0.115 * em,
        outer_width = 0.23 * em,
        inner_ring = hub - inset / 2.0,
        pin_offset = 0.08 * em,
        pin_ring = 2.0 * spindle,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn conic_uses_css_stop_positions_and_wraps_to_accent() {
        let colors = [rgb("#E8B4C4"), rgb("#F2D3C2"), rgb("#C7B5E3")];
        assert_eq!(conic(colors, 0.0), colors[0]);
        assert_eq!(conic(colors, 0.58 / 3.0), colors[1]);
        assert_eq!(conic(colors, 1.16 / 3.0), colors[2]);
        assert_eq!(conic(colors, 0.58), [255; 3]);
        assert_eq!(conic(colors, 1.0), colors[0]);
    }

    #[test]
    fn texture_is_cached_by_theme_colors() {
        let mut palette = Palette::new(&json!({"theme": "mint"}));
        let first = texture(&palette);
        assert!(first.starts_with("data:image/png;base64,iVBORw0KGgo"));
        assert!(Arc::ptr_eq(&first, &texture(&palette)));
        palette.third = "#123456".to_owned();
        assert_ne!(first, texture(&palette));
    }
}
