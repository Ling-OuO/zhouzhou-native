use std::{
    cell::RefCell,
    collections::HashMap,
    fmt::Write,
    path::{Path, PathBuf},
    sync::{LazyLock, OnceLock},
};

use serde::Deserialize;
use swash::{
    scale::ScaleContext,
    shape::ShapeContext,
    zeno::{Command, PathData},
    Charmap, FontRef, GlyphId,
};
use unicode_segmentation::UnicodeSegmentation;

const EM: f32 = 1000.0;
const REGISTERED_WEIGHT: f32 = 400.0;
const MAX_PATHS: usize = 1024;

#[derive(Deserialize)]
struct Entry {
    family: &'static str,
    file: &'static str,
}

struct Face {
    font: FontRef<'static>,
    map: Charmap<'static>,
    baseline: f32,
}

// Share the same asset directory as the OBS HTTP routes. Only the small
// fallback face is embedded, so an incomplete installation can still render.
static ASSETS: OnceLock<PathBuf> = OnceLock::new();
const FALLBACK: &[u8] = include_bytes!("../../../assets/fonts/ZCOOLKuaiLe-Regular.ttf");

pub fn default_assets_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("ZHOUZHOU_ASSETS_DIR").filter(|s| !s.is_empty()) {
        return path.into();
    }
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe.ancestors().skip(1).take(3) {
            let assets = dir.join("assets");
            if assets.join("fonts/manifest.json").is_file() {
                return assets;
            }
        }
    }
    // Cargo tests and examples can be several directories below target/.
    if cfg!(debug_assertions) || cfg!(test) {
        return Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    }
    PathBuf::from("assets")
}

/// Configure once during startup, before the first scene is measured.
pub fn set_overlay_assets_dir(path: &Path) -> Result<(), String> {
    ASSETS
        .set(path.to_owned())
        .map_err(|_| "叠层素材目录已初始化".to_owned())
}

impl Face {
    fn parse(data: &'static [u8]) -> Option<Self> {
        let font = FontRef::from_index(data, 0)?;
        let metrics = font.metrics(&[]).scale(1.0);
        Some(Self {
            font,
            map: font.charmap(),
            baseline: (metrics.ascent - metrics.descent) / 2.0,
        })
    }
}

struct FontSlot {
    entry: Entry,
    data: OnceLock<Vec<u8>>,
    face: OnceLock<Option<Face>>,
}
impl FontSlot {
    fn load(&'static self) -> Option<&'static Face> {
        self.face
            .get_or_init(|| {
                if self.entry.file == "ZCOOLKuaiLe-Regular.ttf" {
                    return Face::parse(FALLBACK);
                }
                let path = ASSETS
                    .get_or_init(default_assets_dir)
                    .join("fonts")
                    .join(self.entry.file);
                let bytes = self
                    .data
                    .get_or_init(|| std::fs::read(&path).unwrap_or_default());
                let face = Face::parse(bytes);
                if face.is_none() {
                    eprintln!("无法使用叠层字体 {}，将使用备用字体", path.display());
                }
                face
            })
            .as_ref()
    }
}

static FACES: LazyLock<Vec<FontSlot>> = LazyLock::new(|| {
    let manifest = include_str!("../../../assets/fonts/manifest.json");
    let mut entries: Vec<Entry> = serde_json::from_str(manifest).expect("bundled font manifest");
    entries.sort_by_key(|entry| entry.family != "思源黑体");
    entries
        .into_iter()
        .map(|entry| FontSlot {
            entry,
            data: OnceLock::new(),
            face: OnceLock::new(),
        })
        .collect()
});

fn face_at(index: usize) -> &'static Face {
    FACES[index].load().expect("font chosen by fallback")
}

fn family_index(family: &str) -> usize {
    family
        .split(',')
        .find_map(|name| {
            let name = name.trim().trim_matches(['\'', '"']);
            FACES.iter().position(|face| {
                face.entry.family == name || face.entry.file.eq_ignore_ascii_case(name)
            })
        })
        .filter(|&index| FACES[index].load().is_some())
        .unwrap_or_else(|| {
            FACES
                .iter()
                .position(|slot| slot.load().is_some())
                .expect("embedded fallback font")
        })
}

fn fallback(primary: usize, cluster: &str) -> (usize, &str) {
    let covers = |index: usize| {
        let Some(face) = FACES[index].load() else {
            return false;
        };
        cluster.chars().all(|ch| {
            matches!(ch, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
                || face.map.map(ch) != 0
        })
    };
    if covers(primary) {
        (primary, cluster)
    } else if let Some(index) = (0..FACES.len()).find(|&index| covers(index)) {
        (index, cluster)
    } else {
        (family_index("思源黑体"), "□")
    }
}

struct Placed {
    face: usize,
    glyph: GlyphId,
    left: f32,
    rise: f32,
    cluster_start: usize,
    width_before: f32,
}

#[derive(Default)]
struct Line {
    glyphs: Vec<Placed>,
    width: f32,
}

impl Line {
    fn append_run(&mut self, face: usize, text: &str, size: f32, spacing: f32) {
        SHAPER.with_borrow_mut(|context| {
            let mut shaper = context
                .builder(face_at(face).font)
                .size(size)
                .variations([("wght", REGISTERED_WEIGHT)])
                .build();
            shaper.add_str(text);
            shaper.shape_with(|cluster| {
                if cluster.is_empty() {
                    return;
                }
                let cluster_start = self.glyphs.len();
                let width_before = self.width;
                if cluster_start != 0 {
                    self.width += spacing;
                }
                for glyph in cluster.glyphs {
                    self.glyphs.push(Placed {
                        face,
                        glyph: glyph.id,
                        left: self.width + glyph.x,
                        rise: glyph.y,
                        cluster_start,
                        width_before,
                    });
                    self.width += glyph.advance;
                }
            });
        });
    }

    fn fit(&mut self, primary: usize, size: f32, spacing: f32, limit: f32) {
        let (face, marker) = fallback(primary, "…");
        let mut dots = Line::default();
        dots.append_run(face, marker, size, spacing);
        while self.width + spacing + dots.width > limit {
            let Some(last) = self.glyphs.last() else {
                break;
            };
            self.width = last.width_before;
            self.glyphs.truncate(last.cluster_start);
        }
        if dots.width <= limit {
            self.append_run(face, marker, size, spacing);
        }
    }
}

fn layout(text: &str, primary: usize, size: f32, spacing: f32, limit: f32) -> Line {
    let mut line = Line::default();
    if size <= 0.0 || !size.is_finite() || !spacing.is_finite() || limit <= 0.0 || limit.is_nan() {
        return line;
    }
    let mut run = String::new();
    let mut face = primary;
    for cluster in text.graphemes(true) {
        if cluster.starts_with(char::is_control) {
            continue;
        }
        let (index, content) = fallback(primary, cluster);
        if !run.is_empty() && (index != face || run.len() >= 512) {
            line.append_run(face, &run, size, spacing);
            run.clear();
            if line.width > limit {
                break;
            }
        }
        face = index;
        run.push_str(content);
    }
    if !run.is_empty() {
        line.append_run(face, &run, size, spacing);
    }
    if line.width > limit {
        line.fit(primary, size, spacing, limit);
    }
    line
}

struct Paths {
    scaler: ScaleContext,
    cache: HashMap<(usize, GlyphId, bool), String>,
}

thread_local! {
    static SHAPER: RefCell<ShapeContext> = RefCell::new(ShapeContext::new());
    static PATHS: RefCell<Paths> = RefCell::new(Paths {
        scaler: ScaleContext::new(),
        cache: HashMap::new(),
    });
}

impl Paths {
    fn get(&mut self, placed: &Placed, bold: bool) -> &str {
        let key = (placed.face, placed.glyph, bold);
        if self.cache.len() >= MAX_PATHS && !self.cache.contains_key(&key) {
            self.cache.clear();
        }
        self.cache.entry(key).or_insert_with(|| {
            let mut scaler = self
                .scaler
                .builder(face_at(placed.face).font)
                .size(EM)
                .variations([("wght", REGISTERED_WEIGHT)])
                .build();
            let Some(mut outline) = scaler.scale_outline(placed.glyph) else {
                return String::new();
            };
            if bold {
                let strength = EM / 72.0;
                outline.embolden(strength, strength);
                for point in outline.points_mut() {
                    point.x -= strength;
                    point.y -= strength;
                }
            }
            let mut path = String::with_capacity(outline.points().len() * 8);
            for command in outline.path().commands() {
                match command {
                    Command::MoveTo(point) => write!(path, "M{:.0} {:.0}", point.x, point.y),
                    Command::LineTo(point) => write!(path, "L{:.0} {:.0}", point.x, point.y),
                    Command::QuadTo(control, point) => write!(
                        path,
                        "Q{:.0} {:.0} {:.0} {:.0}",
                        control.x, control.y, point.x, point.y
                    ),
                    Command::CurveTo(first, second, point) => write!(
                        path,
                        "C{:.0} {:.0} {:.0} {:.0} {:.0} {:.0}",
                        first.x, first.y, second.x, second.y, point.x, point.y
                    ),
                    Command::Close => write!(path, "Z"),
                }
                .unwrap();
            }
            path
        })
    }
}

pub(crate) fn measure(text: &str, family: &str, size: f32, _weight: u16, spacing: f32) -> f32 {
    layout(text, family_index(family), size, spacing, f32::INFINITY).width
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn label(
    text: &str,
    family: &str,
    size: f32,
    center_x: f32,
    center_y: f32,
    max_width: f32,
    weight: u16,
    spacing: f32,
    align: &str,
) -> String {
    let primary = family_index(family);
    let line = layout(text, primary, size, spacing, max_width);
    if line.glyphs.is_empty() || !center_x.is_finite() || !center_y.is_finite() {
        return String::new();
    }
    let left = match align {
        "start" => center_x,
        "end" => center_x - line.width,
        _ => center_x - line.width / 2.0,
    };
    let baseline = center_y + face_at(primary).baseline * size;
    let scale = size / EM;
    let mut svg =
        format!(r#"<g transform="translate({left:.3} {baseline:.3}) scale({scale} -{scale})">"#);
    PATHS.with_borrow_mut(|paths| {
        for glyph in &line.glyphs {
            let data = paths.get(glyph, weight >= 600);
            if !data.is_empty() {
                write!(
                    svg,
                    r#"<path transform="translate({:.2} {:.2})" d="{data}"/>"#,
                    glyph.left / scale,
                    glyph.rise / scale
                )
                .unwrap();
            }
        }
    });
    svg.push_str("</g>");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONG: &str = "站酷快乐体";

    #[test]
    fn all_manifest_fonts_produce_reusable_outlines_and_synthetic_bold() {
        assert_eq!(FACES.len(), 7);
        for (index, face) in FACES.iter().enumerate() {
            let family = face.entry.family;
            assert_eq!(family_index(family), index);
            let draw = |weight| label("舟12", family, 20., 0., 0., 200., weight, 0., "start");
            let normal = draw(400);
            let bold = draw(700);
            assert_eq!(normal.matches("<path ").count(), 3, "{family}");
            assert!(!normal.contains("<text") && !normal.contains("fill="));
            assert_ne!(normal, bold, "{family}");
            assert_eq!(bold, draw(900));
            assert_eq!(normal, draw(400));
        }
    }

    #[test]
    fn measured_width_matches_horizontal_anchors_and_line_box_center() {
        let width = measure("舟粥", SONG, 20., 700, 3.);
        assert!((width - measure("舟粥", SONG, 20., 400, 0.) - 3.).abs() < 0.001);
        for (align, offset) in [("start", 0.), ("middle", width / 2.), ("end", width)] {
            let svg = label("舟粥", SONG, 20., 80., 40., width, 700, 3., align);
            assert!(svg.contains(&format!("translate({:.3} 47.600)", 80. - offset)));
            assert_eq!(svg.matches("<path ").count(), 2);
        }
    }

    #[test]
    fn truncation_reserves_the_ellipsis_and_its_spacing() {
        let draw = |text, limit| label(text, SONG, 20., 0., 0., limit, 700, 2., "middle");
        let limit = measure("舟…", SONG, 20., 700, 2.);
        assert_eq!(draw("舟粥电台", limit), draw("舟…", 200.));
        let ellipsis = measure("…", SONG, 20., 700, 2.);
        assert_eq!(draw("舟粥电台", ellipsis), draw("…", 200.));
        assert!(draw("舟粥电台", ellipsis / 2.).is_empty());
        assert!(draw("舟粥电台", 0.).is_empty());
        assert!(draw("", 200.).is_empty());
    }

    #[test]
    fn fallback_uses_other_bundled_faces_before_a_single_replacement() {
        let primary = family_index(SONG);
        assert_eq!(family_index("unknown"), family_index("思源黑体"));
        assert_eq!(family_index("'站酷快乐体', sans-serif"), primary);
        let (index, cluster) = fallback(primary, "龘");
        assert_ne!(index, primary);
        assert_eq!(cluster, "龘");
        let missing = layout("\u{10ffff}", primary, 20., 0., 100.);
        assert_eq!(missing.glyphs.len(), 1);
        assert_ne!(missing.glyphs[0].glyph, 0);
        let symbols = layout("🎤\u{200d}🎤", primary, 20., 0., 100.);
        assert_eq!(symbols.glyphs.len(), 1);
    }
}
