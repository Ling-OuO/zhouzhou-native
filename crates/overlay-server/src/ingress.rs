use std::sync::LazyLock;

use hmac::{Hmac, Mac};
use regex::Regex;
use serde_json::Value;
use sha2::Sha256;
use zhouzhou_domain::{js, Badge, DanmakuInput};

#[derive(Clone, Debug, PartialEq)]
pub enum ParseOutcome {
    Valid(DanmakuInput),
    Ignored,
    BadSignature,
}

pub trait DanmakuParser: Send + Sync {
    fn parse(
        &self,
        source: &str,
        raw_body: &[u8],
        signature: &str,
        secret: &str,
        body: &Value,
        now: i64,
    ) -> ParseOutcome;
}

#[derive(Debug, Default)]
pub struct CompatibleDanmakuParser;

static SIGNATURE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^sha256=([0-9a-f]+)$").expect("valid signature regex"));

fn verify_signature(raw_body: &[u8], signature: &str, secret: &str) -> bool {
    if secret.is_empty() {
        return true;
    }
    let Some(captures) = SIGNATURE.captures(signature) else {
        return false;
    };
    let Some(provided_hex) = captures.get(1) else {
        return false;
    };
    let Ok(provided) = decode_hex(provided_hex.as_str()) else {
        return false;
    };
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key");
    mac.update(raw_body);
    let expected = mac.finalize().into_bytes();
    if expected.len() != provided.len() {
        return false;
    }
    expected
        .iter()
        .zip(provided.iter())
        .fold(0u8, |acc, (left, right)| acc | (left ^ right))
        == 0
}

fn decode_hex(value: &str) -> Result<Vec<u8>, ()> {
    if value.len() % 2 != 0 {
        return Err(());
    }
    value
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let high = hex_nibble(pair[0]).ok_or(())?;
            let low = hex_nibble(pair[1]).ok_or(())?;
            Ok((high << 4) | low)
        })
        .collect()
}

fn hex_nibble(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

fn finite_badge(value: Option<&Value>) -> Option<Badge> {
    let badge = value.filter(|value| js::truthy(Some(value)))?;
    let level = js::number(badge.get("level"));
    if !level.is_finite() {
        return None;
    }
    let name = badge
        .get("name")
        .map(|name| js::string(Some(name)))
        .unwrap_or_default();
    Some(Badge { name, level })
}

fn timestamp(value: Option<&Value>, now: i64) -> i64 {
    let number = js::number(value);
    if number == 0.0 || !number.is_finite() {
        now
    } else {
        number as i64
    }
}

fn room_id(value: Option<&Value>) -> Option<Value> {
    value
        .filter(|value| js::truthy(Some(value)))
        .map(|value| Value::String(js::string(Some(value))))
}

fn strip_emote_placeholders(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        let character = input[index..]
            .chars()
            .next()
            .expect("valid character boundary");
        if character == '[' {
            let content_start = index + character.len_utf8();
            if let Some(relative_end) = input[content_start..].find(']') {
                let content_end = content_start + relative_end;
                let utf16_units = input[content_start..content_end].encode_utf16().count();
                if (1..=12).contains(&utf16_units) {
                    index = content_end + 1;
                    continue;
                }
            }
        }
        output.push(character);
        index += character.len_utf8();
    }
    output
}

impl DanmakuParser for CompatibleDanmakuParser {
    fn parse(
        &self,
        source: &str,
        raw_body: &[u8],
        signature: &str,
        secret: &str,
        body: &Value,
        now: i64,
    ) -> ParseOutcome {
        if source == "dyhub" && !verify_signature(raw_body, signature, secret) {
            return ParseOutcome::BadSignature;
        }
        if source == "userscript" {
            if body.get("source").and_then(Value::as_str) != Some("userscript") {
                return ParseOutcome::Ignored;
            }
            let text = js::string(body.get("text")).trim().to_string();
            if text.is_empty() || body.get("badge").is_none() {
                return ParseOutcome::Ignored;
            }
            return ParseOutcome::Valid(DanmakuInput {
                nick: Some(js::slice_utf16(&js::string(body.get("nick")), 40)),
                badge: finite_badge(body.get("badge")),
                text,
                ts: Some(timestamp(body.get("ts"), now)),
                source: "userscript".to_string(),
                room_id: room_id(body.get("roomId")),
            });
        }
        if body.get("type").and_then(Value::as_str) != Some("chat") {
            return ParseOutcome::Ignored;
        }
        let content = js::string(body.pointer("/data/content"));
        let text = strip_emote_placeholders(&content).trim().to_string();
        if text.is_empty() {
            return ParseOutcome::Ignored;
        }
        ParseOutcome::Valid(DanmakuInput {
            nick: Some(js::slice_utf16(
                &js::string(body.pointer("/user/nickname")),
                40,
            )),
            badge: finite_badge(body.pointer("/user/fansClub")),
            text,
            ts: Some(timestamp(body.get("ts"), now)),
            source: "dyhub".to_string(),
            room_id: room_id(body.get("roomId")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn signature(raw: &[u8], secret: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(raw);
        format!("sha256={:x}", mac.finalize().into_bytes())
    }

    #[test]
    fn dyhub_signature_is_verified_against_raw_bytes() {
        let body = json!({"type":"chat","data":{"content":"排队 晴天"},"user":{"nickname":"小舟","fansClub":{"name":"舟","level":6}},"roomId":"1","ts":99});
        let raw = serde_json::to_vec(&body).unwrap();
        let sig = signature(&raw, "secret");
        let parsed = CompatibleDanmakuParser.parse("dyhub", &raw, &sig, "secret", &body, 100);
        let ParseOutcome::Valid(input) = parsed else {
            panic!("expected valid");
        };
        assert_eq!(input.text, "排队 晴天");
        assert_eq!(input.badge.unwrap().level, 6.0);
        assert_eq!(
            CompatibleDanmakuParser.parse("dyhub", &raw, "sha256=00", "secret", &body, 100),
            ParseOutcome::BadSignature
        );
    }

    #[test]
    fn userscript_requires_explicit_badge_key() {
        let missing = json!({"source":"userscript","nick":"n","text":"排队 A"});
        assert_eq!(
            CompatibleDanmakuParser.parse("userscript", b"", "", "", &missing, 1),
            ParseOutcome::Ignored
        );
        let valid = json!({"source":"userscript","nick":"n","badge":null,"text":"排队 A","ts":0});
        let ParseOutcome::Valid(input) =
            CompatibleDanmakuParser.parse("userscript", b"", "", "", &valid, 123)
        else {
            panic!("expected valid");
        };
        assert_eq!(input.ts, Some(123));
        assert!(input.badge.is_none());
    }

    #[test]
    fn dyhub_strips_emote_placeholders() {
        let body = json!({"type":"chat","data":{"content":"[比心] 排队 晴天 [哈哈]"},"user":{"nickname":"n"}});
        let ParseOutcome::Valid(input) =
            CompatibleDanmakuParser.parse("dyhub", b"", "", "", &body, 10)
        else {
            panic!("expected valid");
        };
        assert_eq!(input.text, "排队 晴天");
        assert_eq!(input.room_id, None);
    }

    #[test]
    fn dyhub_emote_length_matches_javascript_utf16_semantics() {
        assert_eq!(
            strip_emote_placeholders("[比心]排队[玫瑰] 晴天[笑]"),
            "排队 晴天"
        );
        assert_eq!(strip_emote_placeholders("[123456789012]歌名"), "歌名");
        assert_eq!(
            strip_emote_placeholders("[1234567890123]歌名"),
            "[1234567890123]歌名"
        );
        assert_eq!(strip_emote_placeholders("[]x"), "[]x");
        assert_eq!(strip_emote_placeholders("[[abc]"), "");
        assert_eq!(strip_emote_placeholders("[😀😀😀😀😀😀]x"), "x");
        assert_eq!(
            strip_emote_placeholders("[😀😀😀😀😀😀a]x"),
            "[😀😀😀😀😀😀a]x"
        );
    }
}
