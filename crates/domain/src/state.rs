use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

fn default_resume_to() -> Status {
    Status::Idle
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Idle,
    Singing,
    #[serde(rename = "break")]
    Break,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Song,
    Blindbox,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Badge {
    #[serde(default)]
    pub name: String,
    #[serde(serialize_with = "serialize_js_number")]
    pub level: f64,
}

fn serialize_js_number<S>(value: &f64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    if value.is_finite()
        && value.fract() == 0.0
        && *value >= i64::MIN as f64
        && *value <= i64::MAX as f64
    {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub item_id: String,
    pub kind: ItemKind,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub song_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspended_at: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub request_id: String,
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub badge: Option<Badge>,
    pub kind: ItemKind,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub ts: i64,
    #[serde(default)]
    pub full: bool,
    #[serde(default)]
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dup: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sung {
    pub item_id: String,
    pub title: String,
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub ms: i64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongTimer {
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub paused_acc: i64,
    #[serde(default)]
    pub pause_start: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Total {
    #[serde(default)]
    pub acc: i64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BreakState {
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default = "default_resume_to")]
    pub resume_to: Status,
}

impl Default for BreakState {
    fn default() -> Self {
        Self {
            started_at: None,
            resume_to: Status::Idle,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Pool {
    #[serde(default)]
    pub drawn: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Reveal {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub roll: Vec<Value>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub ended_at: Option<i64>,
    #[serde(default)]
    pub status: Status,
    #[serde(default)]
    pub x: i64,
    #[serde(rename = "N", default)]
    pub n: i64,
    #[serde(default)]
    pub queue: Vec<Item>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suspended: Vec<Item>,
    #[serde(default)]
    pub pending: Vec<Request>,
    #[serde(default)]
    pub current: Option<Item>,
    #[serde(default)]
    pub sung: Vec<Sung>,
    #[serde(default)]
    pub song: SongTimer,
    #[serde(default)]
    pub total: Total,
    #[serde(rename = "break", default)]
    pub break_state: BreakState,
    #[serde(default)]
    pub pool: Pool,
    #[serde(default)]
    pub reveal: Option<Reveal>,
    #[serde(default)]
    pub last_seq: i64,
    #[serde(default)]
    pub undone: Vec<i64>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub settings: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackConfirmation {
    pub confirmed: bool,
    pub state: Status,
    pub item_id: Option<String>,
    pub started_at: Option<i64>,
}

impl State {
    pub fn initial(settings: Value) -> Self {
        Self {
            session_id: None,
            started_at: None,
            hidden: false,
            ended_at: None,
            status: Status::Idle,
            x: 0,
            n: 0,
            queue: Vec::new(),
            suspended: Vec::new(),
            pending: Vec::new(),
            current: None,
            sung: Vec::new(),
            song: SongTimer::default(),
            total: Total::default(),
            break_state: BreakState::default(),
            pool: Pool::default(),
            reveal: None,
            last_seq: 0,
            undone: Vec::new(),
            locked: false,
            settings,
        }
    }

    pub(crate) fn sync_current(&mut self) {
        self.current = self.queue.first().cloned();
    }

    pub fn playback_confirmation(&self) -> PlaybackConfirmation {
        let active = match self.status {
            Status::Singing => true,
            Status::Break => self.break_state.resume_to == Status::Singing,
            Status::Idle => false,
        };
        PlaybackConfirmation {
            confirmed: active && self.current.is_some() && self.song.started_at.is_some(),
            state: self.status,
            item_id: self.current.as_ref().map(|item| item.item_id.clone()),
            started_at: self.song.started_at,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Song {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct SongLibrary {
    #[serde(default)]
    pub songs: Vec<Song>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
