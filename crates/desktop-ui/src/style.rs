//! Style-pack boundary for the native overlay renderer.
//!
//! The live state and layout document are shared by every style. A style pack
//! owns only the visual component tree and its capabilities. This keeps the
//! editor independent from the legacy browser CSS and gives future styles a
//! stable extension point.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StylePackId {
    Walkman,
    Playlist,
    Band,
    Tall,
}

impl StylePackId {
    pub const ALL: [Self; 4] = [Self::Walkman, Self::Playlist, Self::Band, Self::Tall];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Walkman => "walkman",
            Self::Playlist => "list",
            Self::Band => "band",
            Self::Tall => "tall",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Walkman => "随身听",
            Self::Playlist => "歌单",
            Self::Band => "横带",
            Self::Tall => "竖长",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleCapabilities {
    pub album_art: bool,
    pub queue: bool,
    pub history: bool,
    pub ambient: bool,
    pub reveal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StylePack {
    pub id: StylePackId,
    pub label: &'static str,
    pub description: &'static str,
    pub capabilities: StyleCapabilities,
}

pub const BUILTIN_STYLE_PACKS: [StylePack; 4] = [
    StylePack {
        id: StylePackId::Walkman,
        label: "随身听",
        description: "唱片、进度条和控制排为主的播放器卡片",
        capabilities: StyleCapabilities {
            album_art: true,
            queue: true,
            history: true,
            ambient: true,
            reveal: true,
        },
    },
    StylePack {
        id: StylePackId::Playlist,
        label: "歌单",
        description: "当前歌曲和待唱队列同时展开",
        capabilities: StyleCapabilities {
            album_art: false,
            queue: true,
            history: true,
            ambient: true,
            reveal: true,
        },
    },
    StylePack {
        id: StylePackId::Band,
        label: "横带",
        description: "适合放在横向画面边缘的紧凑信息条",
        capabilities: StyleCapabilities {
            album_art: false,
            queue: true,
            history: false,
            ambient: true,
            reveal: true,
        },
    },
    StylePack {
        id: StylePackId::Tall,
        label: "竖长",
        description: "适合人物两侧的竖向信息面板",
        capabilities: StyleCapabilities {
            album_art: false,
            queue: true,
            history: true,
            ambient: true,
            reveal: true,
        },
    },
];

pub fn parse_style_id(value: &str) -> StylePackId {
    match value.trim().to_ascii_lowercase().as_str() {
        "list" | "playlist" => StylePackId::Playlist,
        "band" => StylePackId::Band,
        "tall" => StylePackId::Tall,
        _ => StylePackId::Walkman,
    }
}

pub fn style_pack(value: &str) -> &'static StylePack {
    let id = parse_style_id(value);
    BUILTIN_STYLE_PACKS
        .iter()
        .find(|pack| pack.id == id)
        .expect("every StylePackId has a built-in pack")
}

/// Normalizes the style selector while preserving all other layout fields.
pub fn normalize_layout_style(layout: &Value) -> Value {
    let mut normalized = layout.clone();
    if let Some(panel) = normalized.get_mut("panel").and_then(Value::as_object_mut) {
        let value = panel
            .get("form")
            .and_then(Value::as_str)
            .map(parse_style_id)
            .unwrap_or(StylePackId::Walkman);
        panel.insert(
            "form".to_string(),
            Value::String(value.as_str().to_string()),
        );
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_style_falls_back_without_losing_layout_fields() {
        let layout = json!({
            "panel": {"form": "future-pack", "x": 12},
            "deco": [{"img": "star.png"}]
        });
        let normalized = normalize_layout_style(&layout);
        assert_eq!(normalized["panel"]["form"], "walkman");
        assert_eq!(normalized["panel"]["x"], 12);
        assert_eq!(normalized["deco"][0]["img"], "star.png");
    }

    #[test]
    fn builtins_have_unique_stable_ids() {
        let ids = BUILTIN_STYLE_PACKS.map(|pack| pack.id.as_str());
        let mut unique = ids.to_vec();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
    }
}
