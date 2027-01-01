use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    js,
    reducer::PendingEvent,
    state::{Badge, ItemKind, State},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKindWire {
    Song,
    Blindbox,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedCommand {
    pub kind: ItemKindWire,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decision {
    Auto,
    Pending,
    Ignored,
    Duplicate,
    RoomNotAllowed,
    Locked,
    PerUserCap,
    DuplicateSong,
    Suspended,
    Resumed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HoldCommand {
    Suspend,
    Resume,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteResult {
    pub decision: Decision,
    pub events: Vec<PendingEvent>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DanmakuInput {
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub badge: Option<Badge>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub ts: Option<i64>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub room_id: Option<Value>,
}

#[derive(Clone, Debug)]
struct SeenEntry {
    key: String,
    at: i64,
}

#[derive(Debug, Default)]
pub struct DanmakuRouter {
    seen: VecDeque<SeenEntry>,
    rid_seq: u64,
}

// Match only at the start, and consume one command. Longer forms precede
// their short forms so an empty "排一首" never turns into a request for "一首".
const REQUEST_PREFIXES: &[&str] = &[
    "我想听一首",
    "我要听一首",
    "我想听首",
    "我要听首",
    "想听一首",
    "想听首",
    "再听一首",
    "排队点一首",
    "排队点歌",
    "排队一首",
    "点歌一首",
    "点一首",
    "排一首",
    "来一首",
    "求一首",
    "点一曲",
    "排一曲",
    "来一曲",
    "求一曲",
    "点个歌",
    "排个歌",
    "我想听",
    "我要听",
    "点歌",
    "排队",
    "排歌",
    "点首",
    "排首",
    "来首",
    "求首",
    "点曲",
    "点播",
    "求歌",
    "想听",
    "点个",
    "排个",
    "排",
    "点",
];
const REQUEST_LEAD_INS: &[&str] = &["帮我", "给我", "我想", "我要", "麻烦", "请", "再", "想"];
const TITLE_QUOTES: &[(char, char)] = &[
    ('《', '》'),
    ('「', '」'),
    ('“', '”'),
    ('‘', '’'),
    ('"', '"'),
    ('\'', '\''),
];

fn starts_title(text: &str) -> bool {
    text.starts_with([' ', ':', '：'])
        || TITLE_QUOTES.iter().any(|&(open, _)| text.starts_with(open))
}

// Only use the stripped forms to recognize syntax. Punctuation and particles
// can be part of a literal song title, e.g. 你好吗？ or Hello!.
fn command_syntax(text: &str) -> &str {
    text.trim_end_matches([
        ' ', '?', '？', '!', '！', '。', '.', '~', '～', '…', ',', '，', '、', ';', '；',
    ])
    .trim_end_matches([' ', '啦', '吧', '啊', '呀', '哦', '呢', '嘛'])
}

fn request_parts(text: &str) -> Option<(&'static str, &str)> {
    let prefix = REQUEST_PREFIXES
        .iter()
        .copied()
        .find(|key| text.starts_with(key))?;
    let mut rest = &text[prefix.len()..];
    // A bare 点 would otherwise pick up 点赞、点了关注、点个赞, etc.
    if matches!(prefix, "点" | "点个" | "排个") && !starts_title(rest) {
        return None;
    }
    if (prefix == "排" && rest.starts_with('骨'))
        || (prefix == "排" && matches!(command_syntax(rest), "练中" | "练一下"))
        || (prefix == "排队" && matches!(command_syntax(rest), "成功了" | "成功了吗" | "好久了"))
        || (matches!(prefix, "排队" | "点歌") && rest.starts_with("的人"))
    {
        return None;
    }
    // In 点一首歌《晴天》, 歌 belongs to the command. In 点一首歌声与微笑
    // it is the start of the title.
    if prefix.ends_with('首') {
        if let Some(after) = rest
            .strip_prefix('歌')
            .filter(|s| starts_title(s) || matches!(command_syntax(s), "" | "吗" | "么"))
        {
            rest = after;
        }
    }
    Some((prefix, rest.trim_start_matches([' ', ':', '：'])))
}

fn request_value(text: &str) -> Option<&str> {
    let plain = command_syntax(text);
    let quoted = plain.strip_suffix("可以吗").unwrap_or(plain).trim_end();
    for &(open, close) in TITLE_QUOTES {
        if let Some(title) = quoted
            .strip_prefix(open)
            .and_then(|s| s.strip_suffix(close))
        {
            let title = title.trim();
            if title.is_empty() || (open != close && title.contains([open, close])) {
                return None;
            }
            return Some(title);
        }
    }
    if plain.starts_with(['《', '》', '「', '」'])
        || plain.ends_with(['《', '》', '「', '」'])
        || plain.contains('《') != plain.contains('》')
    {
        return None;
    }
    // Ignore empty prompts and common questions about the queue. An explicit
    // 《title》 above still works even when the song has the same name.
    if matches!(
        plain,
        "" | "吗"
            | "么"
            | "了"
            | "中"
            | "中吗"
            | "了吗"
            | "了没"
            | "一下"
            | "可以吗"
            | "可以么"
            | "怎么点"
            | "怎么排"
            | "规则"
            | "在哪里"
            | "在哪"
            | "要多久"
            | "要排多久"
            | "要等多久"
            | "排多久"
            | "第几了"
            | "还有多久"
            | "还要多久"
            | "多久了"
            | "多久"
            | "多少钱"
            | "还开吗"
            | "怎么点歌"
            | "怎么排队"
            | "怎么弄"
            | "到我了吗"
            | "到我了没"
            | "排到我了吗"
            | "排到哪了"
            | "到哪了"
            | "几首了"
            | "还有几首"
            | "什么歌"
    ) {
        return None;
    }
    Some(text)
}

pub fn parse_command(text: &str) -> Option<ParsedCommand> {
    parse_request(text, crate::song_title::clip)
}

/// Match legacy library titles and aliases before clipping the resolved
/// or unmatched song title for routing. Blind box tags keep their usual limit.
pub fn parse_command_for_lookup(text: &str) -> Option<ParsedCommand> {
    parse_request(text, str::to_owned)
}

fn parse_request(text: &str, song_value: fn(&str) -> String) -> Option<ParsedCommand> {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text = collapsed.trim_start_matches(['!', '！', '/']).trim_start();
    let (prefix, rest) = loop {
        if let Some(parts) = request_parts(text) {
            break parts;
        }
        text = REQUEST_LEAD_INS
            .iter()
            .find_map(|key| text.strip_prefix(key))?
            .trim_start();
    };
    // The original short "排" always requests a literal song, even when the
    // title ends in 盲盒. Other forms accept a non-empty blind box tag.
    let syntax = command_syntax(rest);
    let (kind, value) = match syntax.strip_suffix("盲盒") {
        Some(tag) if prefix != "排" => (ItemKindWire::Blindbox, tag.trim_end()),
        _ => (ItemKindWire::Song, rest),
    };
    let value = request_value(value)?;
    let value = match kind {
        ItemKindWire::Song => song_value(value),
        ItemKindWire::Blindbox => js::slice_utf16(value, 40),
    };
    Some(ParsedCommand { kind, value })
}

const HOLD_PREFIXES: &[&str] = &[
    "我先", "先", "我", "要", "得", "想", "那就", "那", "帮我", "麻烦",
];
const HOLD_SUFFIXES: &[&str] = &[
    "一下下",
    "一下子",
    "一下",
    "一会儿",
    "一会",
    "了",
    "啦",
    "吧",
    "哈",
    "哦",
    "呀",
    "啊",
    "呢",
];
const SUSPEND_CORES: &[&str] = &[
    "暂离",
    "暂缓",
    "挂起",
    "暂时离开",
    "暂时挂起",
    "暂停排队",
    "暂不排队",
];
const RESUME_CORES: &[&str] = &[
    "回来",
    "恢复挂起",
    "取消挂起",
    "恢复排队",
    "取消暂离",
    "恢复暂缓",
    "不挂了",
    "继续排队",
];

/// Recognizes short "hold my queued song" phrases such as 暂离 / 暂缓 / 挂起
/// and the matching "I'm back" phrases. Only the exact phrase (optionally
/// wrapped in polite prefixes/suffixes) matches, so ordinary chat is ignored.
pub fn parse_hold_command(text: &str) -> Option<HoldCommand> {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join("");
    let mut value = collapsed
        .trim_matches(|character: char| {
            character.is_whitespace()
                || matches!(
                    character,
                    '!' | '！' | '。' | '.' | '~' | '～' | ',' | '，' | '?' | '？'
                )
        })
        .to_string();
    if value.is_empty() {
        return None;
    }
    loop {
        if SUSPEND_CORES.contains(&value.as_str()) {
            return Some(HoldCommand::Suspend);
        }
        if RESUME_CORES.contains(&value.as_str()) {
            return Some(HoldCommand::Resume);
        }
        let before = value.len();
        for prefix in HOLD_PREFIXES {
            if let Some(rest) = value.strip_prefix(prefix) {
                if !rest.is_empty() {
                    value = rest.to_string();
                    break;
                }
            }
        }
        if value.len() == before {
            for suffix in HOLD_SUFFIXES {
                if let Some(rest) = value.strip_suffix(suffix) {
                    if !rest.is_empty() {
                        value = rest.to_string();
                        break;
                    }
                }
            }
        }
        if value.len() == before {
            break;
        }
    }
    None
}

fn setting<'a>(settings: &'a Value, key: &str) -> Option<&'a Value> {
    settings.get(key)
}

fn setting_number(settings: &Value, key: &str, fallback: f64) -> f64 {
    match setting(settings, key) {
        None | Some(Value::Null) => fallback,
        value => js::number(value),
    }
}

fn normalized_song(value: &str) -> String {
    const IGNORED: &[char] = &[
        '·', '・', ',', '，', '.', '。', '!', '！', '?', '？', '\'', '"', '“', '”', '‘', '’', '(',
        ')', '（', '）', '-', '—', '_', '~', '～',
    ];
    value
        .to_lowercase()
        .chars()
        .filter(|character| !character.is_whitespace() && !IGNORED.contains(character))
        .collect()
}

impl DanmakuRouter {
    pub fn new() -> Self {
        Self::default()
    }

    fn request_id(&mut self, now: i64) -> String {
        let suffix = self.rid_seq;
        self.rid_seq += 1;
        format!("r{}{}", js::base36(now.max(0) as u64), js::base36(suffix))
    }

    fn remember(&mut self, key: String, now: i64) {
        if let Some(entry) = self.seen.iter_mut().find(|entry| entry.key == key) {
            entry.at = now;
        } else {
            self.seen.push_back(SeenEntry { key, at: now });
        }
        if self.seen.len() > 200 {
            self.seen.pop_front();
        }
    }

    fn last_seen(&self, key: &str) -> Option<i64> {
        self.seen
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| entry.at)
    }

    pub fn route(
        &mut self,
        input: &DanmakuInput,
        settings: &Value,
        state: &State,
        now: i64,
    ) -> RouteResult {
        self.route_parsed(input, parse_command(&input.text), settings, state, now)
    }

    /// A library alias may be resolved before deduplication. Its canonical
    /// title is data, never another command to parse.
    pub fn route_parsed(
        &mut self,
        input: &DanmakuInput,
        command: Option<ParsedCommand>,
        settings: &Value,
        state: &State,
        now: i64,
    ) -> RouteResult {
        let allowed = setting(settings, "anchor").and_then(|anchor| anchor.get("roomId"));
        if let Some(allowed) = allowed.filter(|value| js::truthy(Some(value))) {
            if let Some(room_id) = input
                .room_id
                .as_ref()
                .filter(|value| js::truthy(Some(value)))
            {
                if js::string(Some(room_id)) != js::string(Some(allowed)) {
                    return RouteResult {
                        decision: Decision::RoomNotAllowed,
                        events: vec![],
                    };
                }
            }
        }
        if let Some(hold) = parse_hold_command(&input.text) {
            let nick = js::slice_utf16(input.nick.as_deref().unwrap_or("").trim(), 40);
            if nick.is_empty() {
                return RouteResult {
                    decision: Decision::Ignored,
                    events: vec![],
                };
            }
            let (items, event_kind, decision) = match hold {
                HoldCommand::Suspend => (&state.queue, "queue_suspend", Decision::Suspended),
                HoldCommand::Resume => (&state.suspended, "queue_resume", Decision::Resumed),
            };
            let events = items
                .iter()
                .filter(|item| item.nick.as_deref().map(str::trim) == Some(nick.as_str()))
                .map(|item| PendingEvent {
                    kind: event_kind.to_string(),
                    p: json!({"itemId": item.item_id, "nick": nick, "by": "danmaku"}),
                })
                .collect::<Vec<_>>();
            if events.is_empty() {
                return RouteResult {
                    decision: Decision::Ignored,
                    events: vec![],
                };
            }
            return RouteResult { decision, events };
        }
        if state.locked || setting(settings, "acceptRequests") == Some(&Value::Bool(false)) {
            return RouteResult {
                decision: Decision::Locked,
                events: vec![],
            };
        }
        let Some(command) = command else {
            return RouteResult {
                decision: Decision::Ignored,
                events: vec![],
            };
        };
        let kind = match command.kind {
            ItemKindWire::Song => "song",
            ItemKindWire::Blindbox => "blindbox",
        };
        let key = format!(
            "{}\0{}:{}",
            input.nick.as_deref().unwrap_or(""),
            kind,
            command.value
        );
        if let Some(last) = self.last_seen(&key).filter(|last| *last != 0) {
            if now - last < 3000 {
                return RouteResult {
                    decision: Decision::Duplicate,
                    events: vec![],
                };
            }
        }
        self.remember(key, now);

        let nick = js::slice_utf16(input.nick.as_deref().unwrap_or(""), 40);
        let badge = input.badge.as_ref().filter(|badge| badge.level.is_finite());
        let mut base = json!({
            "nick": nick,
            "badge": badge,
            "kind": kind,
            "value": command.value,
            "source": input.source,
            "ts": input.ts.unwrap_or(now)
        });

        let queue_max = setting_number(settings, "queueMax", 0.0);
        let full = queue_max > 0.0 && state.queue.len() as f64 >= queue_max;
        let all = || {
            state
                .queue
                .iter()
                .map(|item| {
                    (
                        item.kind,
                        item.nick.clone(),
                        if item.title.is_empty() {
                            item.value.clone()
                        } else {
                            item.title.clone()
                        },
                    )
                })
                .chain(state.pending.iter().map(|request| {
                    (
                        request.kind,
                        request.nick.clone(),
                        if request.value.is_empty() {
                            String::new()
                        } else {
                            request.value.clone()
                        },
                    )
                }))
                .collect::<Vec<_>>()
        };
        let per_user = setting_number(settings, "perUserQueueMax", 3.0);
        if per_user > 0.0
            && !nick.is_empty()
            && all()
                .iter()
                .filter(|(_, candidate, _)| candidate.as_deref().unwrap_or("") == nick)
                .count() as f64
                >= per_user
        {
            return RouteResult {
                decision: Decision::PerUserCap,
                events: vec![],
            };
        }

        let duplicate_policy = match setting(settings, "duplicatePolicy") {
            Some(value) if js::truthy(Some(value)) => js::string(Some(value)),
            _ => "allow".to_string(),
        };
        if duplicate_policy != "allow" && command.kind == ItemKindWire::Song {
            let mine = normalized_song(&command.value);
            if !mine.is_empty()
                && all().iter().any(|(item_kind, _, title)| {
                    *item_kind == ItemKind::Song && normalized_song(title) == mine
                })
            {
                if duplicate_policy == "reject" {
                    return RouteResult {
                        decision: Decision::DuplicateSong,
                        events: vec![],
                    };
                }
                base["dup"] = Value::Bool(true);
            }
        }

        let review_enabled = setting(settings, "reviewEnabled") != Some(&Value::Bool(false));
        let auto_approve = || {
            let threshold = setting_number(settings, "autoApproveLevel", 5.0);
            let fan_only = js::truthy(setting(settings, "autoApproveFanClubOnly"));
            setting(settings, "autoApproveEnabled") != Some(&Value::Bool(false))
                && badge.is_some_and(|badge| {
                    threshold < 999.0
                        && badge.level >= threshold
                        && (!fan_only || badge.level > 0.0)
                })
        };
        base["requestId"] = Value::String(self.request_id(now));
        if !full && (!review_enabled || auto_approve()) {
            RouteResult {
                decision: Decision::Auto,
                events: vec![PendingEvent {
                    kind: "request_auto".to_string(),
                    p: base,
                }],
            }
        } else {
            base["full"] = Value::Bool(full);
            RouteResult {
                decision: Decision::Pending,
                events: vec![PendingEvent {
                    kind: "request_in".to_string(),
                    p: base,
                }],
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_song_and_blindbox_commands() {
        assert_eq!(
            parse_command("  排队   晴天  "),
            Some(ParsedCommand {
                kind: ItemKindWire::Song,
                value: "晴天".to_string()
            })
        );
        assert_eq!(
            parse_command("排队 周杰伦 盲盒"),
            Some(ParsedCommand {
                kind: ItemKindWire::Blindbox,
                value: "周杰伦".to_string()
            })
        );
        assert_eq!(
            parse_command("排 稻香"),
            Some(ParsedCommand {
                kind: ItemKindWire::Song,
                value: "稻香".to_string()
            })
        );
        assert!(parse_command("排队盲盒").is_none());
        assert!(parse_command("聊天 排队").is_none());
    }

    #[test]
    fn request_words_accept_direct_titles_separators_and_literal_titles() {
        for (input, title) in [
            ("点歌晴天", "晴天"),
            ("　排队 ： 《晴天》  ", "晴天"),
            ("点一首: 稻香", "稻香"),
            ("排一首青花瓷", "青花瓷"),
            ("点一首歌《稻香》！", "稻香"),
            ("点一首歌声与微笑", "歌声与微笑"),
            ("我想听首歌声与微笑", "歌声与微笑"),
            ("请帮我再点一首《稻香》吧！", "稻香"),
            ("请给我来一首歌《稻香》", "稻香"),
            ("我想再排一首 晴天", "晴天"),
            ("排队点一首《晴天》", "晴天"),
            ("点歌一首《稻香》", "稻香"),
            ("我想听《晴天》可以吗？", "晴天"),
            ("想点一首：晴天", "晴天"),
            ("再排一首 青花瓷", "青花瓷"),
            ("点个《晴天》", "晴天"),
            ("我想听一首《晴天》", "晴天"),
            ("排首　「青花瓷」", "青花瓷"),
            ("来一首 “夜曲”", "夜曲"),
            ("我想听 '晴天'", "晴天"),
            ("请帮我点一首 \"晴天\"", "晴天"),
            ("我要点歌：A   B", "A B"),
            ("！求一首 后来", "后来"),
            ("点《稻香》", "稻香"),
            ("排稻香", "稻香"),
            ("排 古风 盲盒", "古风 盲盒"),
            ("排 古风盲盒！", "古风盲盒！"),
            ("排 骨头", "骨头"),
            ("排练习", "练习"),
            ("点歌《魔法盲盒》！", "魔法盲盒"),
            ("点歌 你好吗？", "你好吗？"),
            ("点歌 Hello!", "Hello!"),
            ("点歌《晴天！》！", "晴天！"),
            ("点歌《还有多久》", "还有多久"),
            ("点歌《盲盒》", "盲盒"),
            ("排队 一首歌", "一首歌"),
            ("点歌 点歌的人", "点歌的人"),
        ] {
            let parsed = parse_command(input).unwrap_or_else(|| panic!("{input}"));
            assert_eq!(parsed.kind, ItemKindWire::Song, "{input}");
            assert_eq!(parsed.value, title, "{input}");
        }
        let long = "舟".repeat(41);
        assert_eq!(
            parse_command(&format!("点歌《{long}》")).unwrap().value,
            "舟".repeat(20)
        );
        assert_eq!(
            parse_command(&format!("排队 {long} 盲盒")).unwrap().value,
            "舟".repeat(40)
        );
        for input in [
            "点歌 古风 盲盒",
            "点歌 古风盲盒！",
            "排队：古风 盲盒？！",
            "点歌《古风》盲盒！",
            "排队古风盲盒",
            "点一首：古风盲盒",
            "排一首 《古风》 盲盒",
        ] {
            let parsed = parse_command(input).unwrap_or_else(|| panic!("{input}"));
            assert_eq!(parsed.kind, ItemKindWire::Blindbox, "{input}");
            assert_eq!(parsed.value, "古风", "{input}");
        }
    }

    #[test]
    fn library_lookup_preserves_the_full_song_but_not_a_longer_blindbox_tag() {
        let common = "舟".repeat(20);
        for suffix in ["甲", "乙"] {
            let title = format!("{common}{suffix}");
            let input = format!("请帮我点一首《{title}》！");
            assert_eq!(parse_command_for_lookup(&input).unwrap().value, title);
            assert_eq!(parse_command(&input).unwrap().value, common);
        }
        let blindbox = format!("点歌 {}盲盒！", "舟".repeat(41));
        assert_eq!(
            parse_command_for_lookup(&blindbox),
            parse_command(&blindbox)
        );
    }

    #[test]
    fn empty_requests_and_ordinary_chat_are_ignored() {
        for prefix in REQUEST_PREFIXES {
            assert!(parse_command(prefix).is_none(), "{prefix}");
        }
        for input in [
            "点歌：",
            "点歌，",
            "点歌 盲盒！",
            "排队 盲盒吧！",
            "点歌 《》盲盒！",
            "排队《",
            "排队 》",
            "点歌《晴天",
            "点歌 晴《天",
            "点歌 晴》天",
            "排队晴天》",
            "点歌 《《》",
            "点歌 「晴天》",
            "点歌 《 》吧",
            "点一首歌！",
            "点一首歌吗？",
            "排一首歌？",
            "我想听首歌",
            "我想听一首歌吧",
            "请帮我再点一首歌！",
            "排队一下吧",
            "点歌怎么点啊？",
            "排队到哪了呀",
            "排队还要多久啊",
            "排队要排多久",
            "排队要等多久呀",
            "排队第几了",
            "排队排多久",
            "排队还有几首呀？",
            "排队排到我了吗？",
            "排队多久了？",
            "排队的人好多",
            "排队成功了吗",
            "排队成功了",
            "排队好久了",
            "排练中",
            "排练一下",
            "排到我了没",
            "排骨真好吃",
            "想听什么歌呀",
            "排队《》",
            "点一首　",
            "排一首！",
            "来一首吧",
            "排队盲盒",
            "点歌 盲盒",
            "点一首歌",
            "排一首歌",
            "想听一首歌",
            "排到我了吗？",
            "点一首《 》盲盒",
            "我想点个赞",
            "点赞",
            "点了关注",
            "这首歌真好听",
            "今天可以点歌吗",
            "点歌吗？",
            "排队了吗",
            "点歌怎么点",
            "排队中",
            "排队要多久？",
            "暂停排队",
            "恢复排队",
        ] {
            assert!(parse_command(input).is_none(), "{input}");
        }
    }

    #[test]
    fn routes_fan_club_request_as_auto() {
        let mut router = DanmakuRouter::new();
        let input = DanmakuInput {
            nick: Some("小舟".into()),
            badge: Some(Badge {
                name: "粉丝团".into(),
                level: 6.0,
            }),
            text: "排队 晴天".into(),
            ts: Some(50),
            source: "dyhub".into(),
            room_id: Some(json!("123")),
        };
        let result = router.route(
            &input,
            &json!({"anchor":{"roomId":"123"},"autoApproveLevel":5}),
            &State::initial(json!({})),
            100,
        );
        assert_eq!(result.decision, Decision::Auto);
        assert_eq!(result.events[0].kind, "request_auto");
        assert_eq!(result.events[0].p["requestId"], "r2s0");
    }

    fn song_request() -> DanmakuInput {
        DanmakuInput {
            nick: Some("小舟".into()),
            text: "排队 晴天".into(),
            ..Default::default()
        }
    }

    fn queued_song() -> crate::state::Item {
        serde_json::from_value(json!({
            "itemId": "q1", "kind": "song", "nick": "小舟", "title": "稻香"
        }))
        .unwrap()
    }

    #[test]
    fn paused_requests_do_not_block_retries_after_reopening() {
        let mut router = DanmakuRouter::new();
        let input = song_request();
        let state = State::initial(json!({}));
        let paused = json!({"acceptRequests": false, "reviewEnabled": false});
        let result = router.route(&input, &paused, &state, 1000);
        assert_eq!(result.decision, Decision::Locked);
        assert!(result.events.is_empty());
        let reopened = router.route(&input, &json!({}), &state, 1001);
        assert_eq!(reopened.decision, Decision::Pending);
    }

    #[test]
    fn disabled_review_bypasses_badge_requirements_but_keeps_duplicate_checks() {
        let mut router = DanmakuRouter::new();
        let input = song_request();
        let mut state = State::initial(json!({}));
        let settings = json!({
            "reviewEnabled": false, "autoApproveEnabled": false, "autoApproveLevel": 999,
            "autoApproveFanClubOnly": true, "duplicatePolicy": "reject"
        });
        let result = router.route(&input, &settings, &state, 1000);
        assert_eq!(result.decision, Decision::Auto);
        assert_eq!(result.events[0].kind, "request_auto");
        let retry = router.route(
            &DanmakuInput {
                text: "点一首：《晴天》".into(),
                ..input.clone()
            },
            &settings,
            &state,
            1001,
        );
        assert_eq!(retry.decision, Decision::Duplicate);

        let mut song = queued_song();
        song.title = "晴 天！".into();
        state.queue.push(song);
        let result = router.route(&input, &settings, &state, 4000);
        assert_eq!(result.decision, Decision::DuplicateSong);
        assert!(result.events.is_empty());
    }

    #[test]
    fn full_queue_requires_review_even_for_eligible_viewers() {
        let mut state = State::initial(json!({}));
        state.queue.push(queued_song());
        let mut input = song_request();
        input.badge = Some(Badge {
            level: 6.0,
            ..Default::default()
        });
        for review in [false, true] {
            let settings = json!({"queueMax": 1, "reviewEnabled": review});
            let result = DanmakuRouter::new().route(&input, &settings, &state, 1000);
            assert_eq!(result.decision, Decision::Pending);
            assert_eq!(result.events[0].kind, "request_in");
            assert_eq!(result.events[0].p["full"], true);
        }
    }

    #[test]
    fn default_user_cap_counts_pending_and_queued_requests_and_zero_is_unlimited() {
        let mut state = State::initial(json!({}));
        state.queue.push(queued_song());
        let input = song_request();
        let mut settings = json!({"reviewEnabled": false});
        for id in ["r1", "r2"] {
            let result = DanmakuRouter::new().route(&input, &settings, &state, 1000);
            assert_eq!(result.decision, Decision::Auto);
            let pending = serde_json::from_value(json!({
                "requestId": id, "kind": "song", "nick": "小舟"
            }))
            .unwrap();
            state.pending.push(pending);
        }
        let capped = DanmakuRouter::new().route(&input, &settings, &state, 1000);
        assert_eq!(capped.decision, Decision::PerUserCap);
        assert!(capped.events.is_empty());
        settings["perUserQueueMax"] = json!(0);
        let unlimited = DanmakuRouter::new().route(&input, &settings, &state, 1000);
        assert_eq!(unlimited.decision, Decision::Auto);
    }

    #[test]
    fn duplicate_is_suppressed_for_three_seconds() {
        let mut router = DanmakuRouter::new();
        let input = DanmakuInput {
            nick: Some("小舟".into()),
            text: "排队 晴天".into(),
            source: "userscript".into(),
            ..Default::default()
        };
        let settings = json!({});
        let state = State::initial(json!({}));
        assert_eq!(
            router.route(&input, &settings, &state, 1000).decision,
            Decision::Pending
        );
        assert_eq!(
            router.route(&input, &settings, &state, 3999).decision,
            Decision::Duplicate
        );
        assert_eq!(
            router.route(&input, &settings, &state, 4000).decision,
            Decision::Pending
        );
    }

    #[test]
    fn parses_hold_and_resume_phrases_only() {
        for phrase in [
            "暂离",
            "我先暂离",
            "暂缓一下吧",
            "挂起",
            "先暂离一下",
            "暂时离开一会儿",
            "我暂时挂起啦",
        ] {
            assert_eq!(
                parse_hold_command(phrase),
                Some(HoldCommand::Suspend),
                "{phrase}"
            );
        }
        for phrase in [
            "回来",
            "我回来了",
            "恢复排队",
            "取消挂起",
            "继续排队吧",
            "先恢复挂起一下",
            "不挂了",
            "我先不挂了",
        ] {
            assert_eq!(
                parse_hold_command(phrase),
                Some(HoldCommand::Resume),
                "{phrase}"
            );
        }
        for phrase in [
            "普通聊天",
            "排队 暂离",
            "今天天气不错",
            "暂离是什么意思",
            "我先去吃饭",
        ] {
            assert_eq!(parse_hold_command(phrase), None, "{phrase}");
        }
    }

    #[test]
    fn routes_hold_command_to_matching_viewer_queue_items() {
        let mut router = DanmakuRouter::new();
        let mut state = State::initial(json!({}));
        let mut first = queued_song();
        first.nick = Some("小舟".into());
        let mut second = queued_song();
        second.item_id = "q2".into();
        second.nick = Some("小舟".into());
        let mut other = queued_song();
        other.item_id = "q3".into();
        other.nick = Some("别人".into());
        state.queue.extend([first, second, other]);

        let input = DanmakuInput {
            nick: Some("小舟".into()),
            text: "我先暂离一下".into(),
            ..Default::default()
        };
        let result = router.route(&input, &json!({}), &state, 1000);
        assert_eq!(result.decision, Decision::Suspended);
        assert_eq!(result.events.len(), 2);
        assert_eq!(result.events[0].kind, "queue_suspend");
        assert_eq!(result.events[0].p["itemId"], "q1");
        assert_eq!(result.events[0].p["by"], "danmaku");
        assert_eq!(result.events[1].p["itemId"], "q2");

        let stranger = DanmakuInput {
            nick: Some("路人".into()),
            text: "暂离".into(),
            ..Default::default()
        };
        let result = router.route(&stranger, &json!({}), &state, 1000);
        assert_eq!(result.decision, Decision::Ignored);
        assert!(result.events.is_empty());

        let paused = json!({"acceptRequests": false});
        let result = router.route(&input, &paused, &state, 1000);
        assert_eq!(result.decision, Decision::Suspended);

        let mut suspended_state = state.clone();
        let held = suspended_state.queue.remove(0);
        suspended_state.queue.remove(0);
        suspended_state.suspended.push(held);
        let resume = DanmakuInput {
            nick: Some("小舟".into()),
            text: "我回来了".into(),
            ..Default::default()
        };
        let result = router.route(&resume, &json!({}), &suspended_state, 1000);
        assert_eq!(result.decision, Decision::Resumed);
        assert_eq!(result.events.len(), 1);
        assert_eq!(result.events[0].kind, "queue_resume");
        assert_eq!(result.events[0].p["itemId"], "q1");
    }
}
