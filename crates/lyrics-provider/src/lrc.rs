use std::collections::BTreeMap;

use crate::{LyricLine, LyricsDocument};

fn parse_timestamp(raw: &str) -> Option<u64> {
    let (minutes, rest) = raw.split_once(':')?;
    let minutes: u64 = minutes.trim().parse().ok()?;
    let (seconds, fraction) = match rest.split_once('.') {
        Some((seconds, fraction)) => (seconds, Some(fraction)),
        None => match rest.split_once(':') {
            Some((seconds, fraction)) => (seconds, Some(fraction)),
            None => (rest, None),
        },
    };
    let seconds: u64 = seconds.trim().parse().ok()?;
    let millis = match fraction {
        Some(fraction) => {
            let digits = fraction.trim();
            if digits.is_empty() || !digits.chars().all(|character| character.is_ascii_digit()) {
                return None;
            }
            let mut padded = digits.chars().take(3).collect::<String>();
            while padded.len() < 3 {
                padded.push('0');
            }
            padded.parse::<u64>().ok()?
        }
        None => 0,
    };
    Some(minutes.checked_mul(60_000)? + seconds * 1000 + millis)
}

fn parse_tag(line: &str) -> Option<(String, String)> {
    if !line.starts_with('[') {
        return None;
    }
    let end = line.find(']')?;
    let key = &line[1..end];
    let (name, value) = key.split_once(':')?;
    if value
        .chars()
        .all(|character| character.is_ascii_digit() || character == '.')
    {
        return None;
    }
    Some((name.trim().to_string(), value.trim().to_string()))
}

fn parse_timed_lines(raw: &str) -> Vec<(u64, String)> {
    let mut timed = Vec::new();
    for line in raw.lines() {
        let mut rest = line.trim();
        if rest.is_empty() {
            continue;
        }
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else {
                break;
            };
            let inside = &rest[1..end];
            let Some(timestamp) = parse_timestamp(inside) else {
                break;
            };
            timestamps.push(timestamp);
            rest = &rest[end + 1..];
        }
        if timestamps.is_empty() {
            continue;
        }
        let text = rest.trim().to_string();
        for timestamp in timestamps {
            timed.push((timestamp, text.clone()));
        }
    }
    timed.sort_by_key(|(timestamp, _)| *timestamp);
    timed
}

pub fn parse_lrc(lrc: &str, translation: Option<&str>, duration_ms: Option<u64>) -> LyricsDocument {
    let mut metadata: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in lrc.lines() {
        if let Some((key, value)) = parse_tag(line.trim()) {
            if !value.is_empty() {
                metadata.entry(key).or_default().push(value);
            }
        }
    }
    let translations: BTreeMap<u64, String> = translation
        .map(parse_timed_lines)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, text)| !text.is_empty())
        .collect();
    let timed = parse_timed_lines(lrc);
    let mut lines = Vec::with_capacity(timed.len());
    for (index, (start_ms, text)) in timed.iter().enumerate() {
        if text.is_empty() && !translations.contains_key(start_ms) {
            continue;
        }
        let next_start = timed
            .iter()
            .skip(index + 1)
            .find(|(next, _)| next > start_ms)
            .map(|(next, _)| *next);
        let end_ms = next_start
            .or_else(|| duration_ms.filter(|duration| *duration > *start_ms))
            .unwrap_or_else(|| start_ms.saturating_add(10_000));
        lines.push(LyricLine {
            start_ms: *start_ms,
            end_ms,
            text: text.clone(),
            translation: translations.get(start_ms).cloned(),
            roman: None,
            words: Vec::new(),
            agent: None,
        });
    }
    LyricsDocument {
        provider: "netease".to_string(),
        source_url: String::new(),
        track_id: String::new(),
        format: "lrc".to_string(),
        word_synced: false,
        lines,
        metadata,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiple_timestamps_and_translations() {
        let lrc = "[ti:晴天]\n[00:29.23]故事的小黄花\n[00:32.72][00:35.00]从出生那年就飘着\n";
        let translation = "[00:29.23]The little yellow flower\n[00:32.72]Floating since birth\n";
        let document = parse_lrc(lrc, Some(translation), Some(270_000));
        assert_eq!(document.lines.len(), 3);
        assert_eq!(document.lines[0].start_ms, 29_230);
        assert_eq!(document.lines[0].end_ms, 32_720);
        assert_eq!(
            document.lines[0].translation.as_deref(),
            Some("The little yellow flower")
        );
        assert_eq!(document.lines[1].start_ms, 32_720);
        assert_eq!(document.lines[1].end_ms, 35_000);
        assert_eq!(document.lines[2].end_ms, 270_000);
        assert_eq!(document.metadata["ti"], vec!["晴天"]);
        assert!(!document.word_synced);
    }

    #[test]
    fn ignores_metadata_without_timestamps() {
        let document = parse_lrc("[ar:周杰伦]\n[00:01.5]Hello\n", None, None);
        assert_eq!(document.lines.len(), 1);
        assert_eq!(document.lines[0].start_ms, 1_500);
        assert_eq!(document.lines[0].end_ms, 11_500);
    }
}
