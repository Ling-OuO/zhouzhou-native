use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::state::{Song, SongLibrary};

impl Song {
    pub fn duration_ms(&self) -> Option<u64> {
        if let Some(millis) = self
            .extra
            .get("durationMs")
            .and_then(serde_json::Value::as_u64)
            .filter(|millis| *millis > 0)
        {
            return Some(millis);
        }
        self.extra
            .get("durationSec")
            .and_then(serde_json::Value::as_u64)
            .filter(|seconds| *seconds > 0)
            .and_then(|seconds| seconds.checked_mul(1000))
    }

    pub fn duration_sec(&self) -> Option<u64> {
        self.duration_ms().map(|millis| (millis + 500) / 1000)
    }

    pub fn duration_source(&self) -> &str {
        self.extra
            .get("durationSource")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|source| !source.is_empty())
            .unwrap_or_else(|| {
                if self.duration_ms().is_some() {
                    "library"
                } else {
                    "unknown"
                }
            })
    }

    pub fn ncm_id(&self) -> Option<&str> {
        self.extra
            .get("ncmId")
            .or_else(|| self.extra.get("metadataTrackId"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
    }

    pub fn aliases(&self) -> impl Iterator<Item = &str> {
        self.extra
            .get("aliases")
            .and_then(|value| value.as_array())
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str())
    }

    pub fn allow_blindbox(&self) -> bool {
        self.extra
            .get("allowBlindbox")
            .and_then(|value| value.as_bool())
            .unwrap_or(true)
    }
}

pub trait RandomSource {
    fn int(&mut self, upper: usize) -> usize;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum DrawOutcome {
    Ok { song: Song, roll: Vec<String> },
    Err { reason: String },
}

pub fn norm(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

fn utf16(value: &str) -> Vec<u16> {
    value.encode_utf16().collect()
}

pub fn fuzzy(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a.contains(b) || b.contains(a) {
        return true;
    }
    let a = utf16(a);
    let b = utf16(b);
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (mut i, mut j, mut diffs) = (0usize, 0usize, 0usize);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        diffs += 1;
        if diffs > 1 {
            return false;
        }
        if a.len() > b.len() {
            i += 1;
        } else if a.len() < b.len() {
            j += 1;
        } else {
            i += 1;
            j += 1;
        }
    }
    true
}

pub fn matches_tag(song: &Song, tag: &str) -> bool {
    let target = norm(tag);
    song.tags
        .iter()
        .any(|candidate| fuzzy(&norm(candidate), &target))
}

pub fn candidates(library: &SongLibrary, tag: &str, drawn: &[String]) -> Vec<Song> {
    let drawn: HashSet<&str> = drawn.iter().map(String::as_str).collect();
    library
        .songs
        .iter()
        .filter(|song| {
            song.allow_blindbox() && !drawn.contains(song.id.as_str()) && matches_tag(song, tag)
        })
        .cloned()
        .collect()
}

pub fn draw_with_rng<R: RandomSource + ?Sized>(
    library: &SongLibrary,
    tag: &str,
    drawn: &[String],
    rng: &mut R,
) -> DrawOutcome {
    let matched: Vec<&Song> = library
        .songs
        .iter()
        .filter(|song| song.allow_blindbox() && matches_tag(song, tag))
        .collect();
    if matched.is_empty() {
        return DrawOutcome::Err {
            reason: "no-match".to_string(),
        };
    }
    let pool: Vec<&Song> = matched
        .into_iter()
        .filter(|song| !drawn.contains(&song.id))
        .collect();
    if pool.is_empty() {
        return DrawOutcome::Err {
            reason: "exhausted".to_string(),
        };
    }
    let index = rng.int(pool.len());
    let song = pool[index].clone();
    let mut decoys: Vec<&Song> = pool
        .iter()
        .enumerate()
        .filter_map(|(candidate_index, song)| (candidate_index != index).then_some(*song))
        .collect();
    let mut roll = Vec::new();
    while roll.len() < 2 && !decoys.is_empty() {
        let choice = rng.int(decoys.len());
        roll.push(decoys.remove(choice).title.clone());
    }
    if roll.len() == 2 && rng.int(2) != 0 {
        roll.reverse();
    }
    roll.push(song.title.clone());
    DrawOutcome::Ok { song, roll }
}

pub fn parse_bulk(text: &str, start_id: usize) -> Vec<Song> {
    let mut result = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line).trim();
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split('|');
        let title = fields.next().unwrap_or_default().trim();
        if title.is_empty() {
            continue;
        }
        let tags = fields
            .next()
            .unwrap_or_default()
            .split([',', '，', '、'])
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_string)
            .collect();
        result.push(Song {
            id: format!("s_{}", start_id + result.len()),
            title: title.to_string(),
            tags,
            extra: Default::default(),
        });
    }
    result
}

pub fn next_id(library: &SongLibrary, now_ms: i64, random: usize) -> String {
    format!(
        "s_{}_{}_{}",
        library.songs.len() + 1,
        crate::js::base36(now_ms.max(0) as u64),
        crate::js::base36(random as u64)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Fixed(Vec<usize>);
    impl RandomSource for Fixed {
        fn int(&mut self, upper: usize) -> usize {
            self.0.remove(0) % upper
        }
    }

    fn library() -> SongLibrary {
        serde_json::from_value(json!({"songs":[
            {"id":"1","title":"A","tags":["流行"]},
            {"id":"2","title":"B","tags":["流行"]},
            {"id":"3","title":"C","tags":["流行"]},
            {"id":"4","title":"D","tags":["古风"]}
        ]}))
        .unwrap()
    }

    #[test]
    fn fuzzy_matches_substrings_and_one_edit() {
        assert!(fuzzy("流行歌曲", "流行"));
        assert!(fuzzy("流行", "流刑"));
        assert!(!fuzzy("流行", "古风"));
    }

    #[test]
    fn draw_is_reproducible_with_injected_randomness() {
        let mut rng = Fixed(vec![1, 1, 0, 1]);
        let outcome = draw_with_rng(&library(), "流行", &[], &mut rng);
        assert_eq!(
            outcome,
            DrawOutcome::Ok {
                song: library().songs[1].clone(),
                roll: vec!["A".into(), "C".into(), "B".into()]
            }
        );
    }

    #[test]
    fn disabled_songs_are_excluded_from_candidates_and_rolls() {
        let mut library = library();
        for song in &mut library.songs[1..] {
            song.extra.insert("allowBlindbox".into(), json!(false));
        }
        assert_eq!(candidates(&library, "流行", &[]), library.songs[..1]);
        let mut rng = Fixed(vec![0]);
        assert_eq!(
            draw_with_rng(&library, "流行", &[], &mut rng),
            DrawOutcome::Ok {
                song: library.songs[0].clone(),
                roll: vec!["A".into()],
            }
        );
        assert_eq!(
            draw_with_rng(&library, "流行", &["1".into()], &mut rng),
            DrawOutcome::Err {
                reason: "exhausted".into()
            }
        );
        assert_eq!(
            draw_with_rng(&library, "古风", &[], &mut rng),
            DrawOutcome::Err {
                reason: "no-match".into()
            }
        );
    }

    #[test]
    fn bulk_parser_matches_original_format() {
        let songs = parse_bulk(" 晴天 | 周杰伦, 流行，经典\n\n无标签\n", 7);
        assert_eq!(songs[0].id, "s_7");
        assert_eq!(songs[0].tags, ["周杰伦", "流行", "经典"]);
        assert_eq!(songs[1].id, "s_8");
        assert!(songs[1].tags.is_empty());
    }

    #[test]
    fn duration_uses_real_millisecond_metadata_before_legacy_seconds() {
        let song: Song = serde_json::from_value(json!({
            "id": "1",
            "title": "晴天",
            "durationSec": 240,
            "durationMs": 270738,
            "durationSource": "netease"
        }))
        .unwrap();
        assert_eq!(song.duration_ms(), Some(270_738));
        assert_eq!(song.duration_sec(), Some(271));
        assert_eq!(song.duration_source(), "netease");
        let legacy: Song = serde_json::from_value(json!({
            "id": "2",
            "title": "旧数据",
            "durationSec": 200
        }))
        .unwrap();
        assert_eq!(legacy.duration_ms(), Some(200_000));
        assert_eq!(legacy.duration_source(), "library");
        let unknown: Song = serde_json::from_value(json!({"id": "3", "title": "未知"})).unwrap();
        assert_eq!(unknown.duration_ms(), None);
        assert_eq!(unknown.duration_sec(), None);
        assert_eq!(unknown.duration_source(), "unknown");
    }
}
