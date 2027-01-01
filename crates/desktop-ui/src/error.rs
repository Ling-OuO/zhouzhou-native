use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleError {
    pub code: String,
    pub message: String,
    pub detail: Option<String>,
}

impl ConsoleError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn from_code(code: &str) -> Self {
        let message = match code {
            "empty" => "内容不能为空".to_string(),
            "title-too-long" => format!(
                "歌名最多 {} 字，请缩短后再试",
                zhouzhou_domain::song_title::LIMIT
            ),
            "not-found" => "未找到对应项目，列表可能已刷新".to_string(),
            "not-live" => "当前尚未开播，无法结束直播".to_string(),
            "queue-empty" => "当前没有可操作的歌曲".to_string(),
            "break" => "休息中，无法执行该操作".to_string(),
            "not-idle" => "当前正在演唱或休息，暂时不能揭晓盲盒".to_string(),
            "not-blindbox" => "当前项目不是盲盒，无法揭晓".to_string(),
            "draw-first" => "请先揭晓盲盒，再开始演唱".to_string(),
            "already-drawn" => "当前盲盒已经揭晓".to_string(),
            "no-match" => "曲库中没有匹配该标签的歌曲".to_string(),
            "exhausted" => "该标签下的歌曲已经全部抽完".to_string(),
            "nothing-to-undo" => "没有可撤销的操作".to_string(),
            "no-pending" => "没有待确认的点歌".to_string(),
            "nothing-to-restore" => "没有可恢复的上一场".to_string(),
            "unknown-op" => "不支持的曲库操作".to_string(),
            "unknown-action" => "运行时无法识别该操作".to_string(),
            other => format!("操作失败（{other}）"),
        };
        Self::new(code, message).with_detail(code)
    }

    pub fn runtime(detail: impl Into<String>) -> Self {
        let detail = detail.into();
        Self::new("runtime-error", format!("核心运行时错误：{detail}")).with_detail(detail)
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        let message = message.into();
        Self::new("invalid-argument", message.clone()).with_detail(message)
    }

    pub fn diagnostic_text(&self) -> String {
        if self.code == "invalid-argument" {
            return self.message.clone();
        }
        match &self.detail {
            Some(detail) if !detail.is_empty() && detail != &self.code => {
                format!("{}（{}；{}）", self.message, self.code, detail)
            }
            _ => format!("{}（{}）", self.message, self.code),
        }
    }
}

impl fmt::Display for ConsoleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ConsoleError {}
