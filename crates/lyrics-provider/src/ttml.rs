use std::collections::BTreeMap;
use std::fmt;

use crate::{LyricLine, LyricWord, LyricsDocument};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TtmlParseError {
    pub message: String,
}

impl fmt::Display for TtmlParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for TtmlParseError {}

fn attribute_local<'a, 'input>(node: roxmltree::Node<'a, 'input>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}

fn parse_fraction_ms(fraction: &str) -> Option<u64> {
    if fraction.is_empty() || !fraction.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }
    let mut digits = fraction.chars().take(3).collect::<String>();
    while digits.len() < 3 {
        digits.push('0');
    }
    digits.parse().ok()
}

fn parse_seconds(raw: &str) -> Option<u64> {
    let (seconds, fraction) = match raw.split_once('.') {
        Some((seconds, fraction)) => (seconds, Some(fraction)),
        None => match raw.split_once(',') {
            Some((seconds, fraction)) => (seconds, Some(fraction)),
            None => (raw, None),
        },
    };
    let seconds: u64 = seconds.parse().ok()?;
    let millis = match fraction {
        Some(fraction) => parse_fraction_ms(fraction)?,
        None => 0,
    };
    Some(seconds * 1000 + millis)
}

fn parse_time(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let parts: Vec<&str> = raw.split(':').collect();
    match parts.as_slice() {
        [seconds] => parse_seconds(seconds),
        [minutes, seconds] => {
            let minutes: u64 = minutes.parse().ok()?;
            Some(minutes.checked_mul(60_000)? + parse_seconds(seconds)?)
        }
        [hours, minutes, seconds] => {
            let hours: u64 = hours.parse().ok()?;
            let minutes: u64 = minutes.parse().ok()?;
            Some(
                hours
                    .checked_mul(3_600_000)?
                    .checked_add(minutes.checked_mul(60_000)?)?
                    .checked_add(parse_seconds(seconds)?)?,
            )
        }
        _ => None,
    }
}

fn collect_all_text(node: roxmltree::Node<'_, '_>) -> String {
    let mut text = String::new();
    for descendant in node.descendants() {
        if descendant.is_text() {
            if let Some(value) = descendant.text() {
                text.push_str(value);
            }
        }
    }
    text
}

struct LineCollector {
    main: String,
    translation: String,
    roman: String,
    words: Vec<LyricWord>,
}

impl LineCollector {
    fn new() -> Self {
        Self {
            main: String::new(),
            translation: String::new(),
            roman: String::new(),
            words: Vec::new(),
        }
    }

    fn push_text(&mut self, role: Option<&str>, value: &str) {
        match role {
            Some("x-translation") => self.translation.push_str(value),
            Some("x-roman") => self.roman.push_str(value),
            _ => self.main.push_str(value),
        }
    }

    fn collect(&mut self, node: roxmltree::Node<'_, '_>, inherited_role: Option<&str>) {
        for child in node.children() {
            if child.is_text() {
                if let Some(value) = child.text() {
                    if !value.trim().is_empty() {
                        self.push_text(inherited_role, value);
                    }
                }
                continue;
            }
            if !child.is_element() {
                continue;
            }
            let local = child.tag_name().name();
            if local == "br" {
                if !matches!(inherited_role, Some("x-translation" | "x-roman")) {
                    self.main.push('\n');
                }
                continue;
            }
            let role = attribute_local(child, "role").or(inherited_role);
            if local == "span" {
                let begin = attribute_local(child, "begin").and_then(parse_time);
                let end = attribute_local(child, "end").and_then(parse_time);
                let is_special = matches!(role, Some("x-translation" | "x-roman"));
                if let (Some(begin), Some(end)) = (begin, end) {
                    let raw = collect_all_text(child);
                    if !is_special {
                        self.main.push_str(&raw);
                        if !raw.is_empty() {
                            self.words.push(LyricWord {
                                text: raw,
                                start_ms: begin,
                                end_ms: end.max(begin),
                            });
                        }
                        continue;
                    }
                }
            }
            self.collect(child, role);
        }
    }
}

fn optional_trimmed(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub fn parse_ttml(xml: &str) -> Result<LyricsDocument, TtmlParseError> {
    let document = roxmltree::Document::parse(xml).map_err(|error| TtmlParseError {
        message: format!("invalid TTML: {error}"),
    })?;
    let root = document.root_element();
    if root.tag_name().name() != "tt" {
        return Err(TtmlParseError {
            message: "invalid TTML: root element must be <tt>".to_string(),
        });
    }
    let mut metadata: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for node in root.descendants() {
        if node.is_element() && node.tag_name().name() == "meta" {
            let key = attribute_local(node, "key").unwrap_or("").trim();
            let value = attribute_local(node, "value").unwrap_or("").trim();
            if !key.is_empty() && !value.is_empty() {
                metadata
                    .entry(key.to_string())
                    .or_default()
                    .push(value.to_string());
            }
        }
    }

    let mut lines = Vec::new();
    for paragraph in root
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "p")
    {
        let paragraph_role = attribute_local(paragraph, "role");
        if matches!(paragraph_role, Some("x-translation" | "x-roman")) {
            continue;
        }
        let Some(start_ms) = attribute_local(paragraph, "begin").and_then(parse_time) else {
            continue;
        };
        let end_ms = attribute_local(paragraph, "end")
            .and_then(parse_time)
            .unwrap_or(start_ms)
            .max(start_ms);
        let mut collector = LineCollector::new();
        collector.collect(paragraph, None);
        let text = collector.main.trim().to_string();
        let translation = optional_trimmed(&collector.translation);
        let roman = optional_trimmed(&collector.roman);
        if text.is_empty() && translation.is_none() && roman.is_none() {
            continue;
        }
        lines.push(LyricLine {
            start_ms,
            end_ms,
            text,
            translation,
            roman,
            words: collector.words,
            agent: attribute_local(paragraph, "agent").map(str::to_string),
        });
    }
    lines.sort_by_key(|line| line.start_ms);
    let word_synced = lines.iter().any(|line| !line.words.is_empty());
    let track_id = metadata
        .get("ncmMusicId")
        .and_then(|values| values.first())
        .cloned()
        .unwrap_or_default();
    Ok(LyricsDocument {
        provider: "amll-ttml-db".to_string(),
        source_url: String::new(),
        track_id,
        format: "ttml".to_string(),
        word_synced,
        lines,
        metadata,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xmlns:amll="http://www.example.com/ns/amll">
      <head><metadata>
        <amll:meta key="musicName" value="晴天"/>
        <amll:meta key="artists" value="周杰伦"/>
        <amll:meta key="ncmMusicId" value="186016"/>
      </metadata></head>
      <body dur="04:25.541"><div>
        <p begin="00:29.231" end="00:32.723" ttm:agent="v1">
          <span begin="00:29.231" end="00:29.692">故</span><span begin="00:29.692" end="00:30.057">事</span>
          <span ttm:role="x-translation">The story</span>
          <span ttm:role="x-roman">gu shi</span>
        </p>
        <p begin="00:32.723" end="00:36.238" ttm:agent="v1"><span begin="00:32.723" end="00:36.238">从出生那年就飘着</span></p>
      </div></body>
    </tt>"#;

    #[test]
    fn parses_ttml_metadata_words_and_translations() {
        let document = parse_ttml(SAMPLE).unwrap();
        assert_eq!(document.track_id, "186016");
        assert_eq!(document.metadata["musicName"], vec!["晴天"]);
        assert!(document.word_synced);
        assert_eq!(document.lines.len(), 2);
        let first = &document.lines[0];
        assert_eq!(first.text, "故事");
        assert_eq!(first.translation.as_deref(), Some("The story"));
        assert_eq!(first.roman.as_deref(), Some("gu shi"));
        assert_eq!(first.start_ms, 29_231);
        assert_eq!(first.end_ms, 32_723);
        assert_eq!(first.agent.as_deref(), Some("v1"));
        assert_eq!(first.words.len(), 2);
        assert_eq!(first.words[0].text, "故");
    }

    #[test]
    fn preserves_spaces_between_english_words() {
        let xml = r#"<tt><body><p begin="1.000" end="2.500"><span begin="1.000" end="1.300">Couldn't</span><span begin="1.300" end="1.700"> beat</span><span begin="1.700" end="2.000"> her</span></p></body></tt>"#;
        let document = parse_ttml(xml).unwrap();
        assert_eq!(document.lines[0].text, "Couldn't beat her");
        assert_eq!(document.lines[0].words[1].text, " beat");
    }

    #[test]
    fn rejects_invalid_xml_and_wrong_root() {
        assert!(parse_ttml("<tt><body>").is_err());
        assert!(parse_ttml("<html></html>").is_err());
    }
}
