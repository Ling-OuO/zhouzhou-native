use crate::error::ConsoleError;

const HOTKEYS: [(&str, &str); 8] = [
    ("F1", "开始演唱 / 完成本首"),
    ("F2", "进入 / 退出休息"),
    ("F3", "揭晓盲盒"),
    ("F4", "撤销上一步"),
    ("F5", "跳过当前歌曲"),
    ("F6", "通过当前待审"),
    ("F7", "拒绝当前待审"),
    ("F9", "隐藏 / 显示叠层"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyRegistration {
    Pending,
    Registered,
    Failed,
}

impl HotkeyRegistration {
    pub fn key(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Registered => "registered",
            Self::Failed => "failed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "等待宿主注册",
            Self::Registered => "已注册",
            Self::Failed => "注册失败",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub key: String,
    pub action: String,
    pub state: HotkeyRegistration,
    pub detail: String,
}

impl HotkeyBinding {
    pub fn status_text(&self) -> String {
        if self.detail.trim().is_empty() {
            self.state.label().to_string()
        } else {
            format!("{} · {}", self.state.label(), self.detail)
        }
    }

    pub fn is_registered(&self) -> bool {
        self.state == HotkeyRegistration::Registered
    }

    pub fn is_failed(&self) -> bool {
        self.state == HotkeyRegistration::Failed
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyRegistry {
    bindings: Vec<HotkeyBinding>,
}

impl Default for HotkeyRegistry {
    fn default() -> Self {
        Self {
            bindings: HOTKEYS
                .into_iter()
                .map(|(key, action)| HotkeyBinding {
                    key: key.to_string(),
                    action: action.to_string(),
                    state: HotkeyRegistration::Pending,
                    detail: "等待宿主上报注册结果".to_string(),
                })
                .collect(),
        }
    }
}

impl HotkeyRegistry {
    pub fn bindings(&self) -> &[HotkeyBinding] {
        &self.bindings
    }

    pub fn get(&self, key: &str) -> Option<&HotkeyBinding> {
        let normalized = normalize_key(key);
        self.bindings
            .iter()
            .find(|binding| binding.key == normalized)
    }

    pub fn report(
        &mut self,
        key: &str,
        state: HotkeyRegistration,
        detail: impl Into<String>,
    ) -> Result<(), ConsoleError> {
        let normalized = normalize_key(key);
        let Some(binding) = self
            .bindings
            .iter_mut()
            .find(|binding| binding.key == normalized)
        else {
            return Err(ConsoleError::invalid_argument(format!(
                "不支持的快捷键：{key}（仅支持 F1–F7、F9）"
            )));
        };
        binding.state = state;
        let detail = detail.into();
        binding.detail = if detail.trim().is_empty() {
            state.label().to_string()
        } else {
            detail
        };
        Ok(())
    }

    pub fn mark_registered(&mut self, key: &str) -> Result<(), ConsoleError> {
        self.report(key, HotkeyRegistration::Registered, "宿主已注册")
    }

    pub fn mark_failed(
        &mut self,
        key: &str,
        detail: impl Into<String>,
    ) -> Result<(), ConsoleError> {
        self.report(key, HotkeyRegistration::Failed, detail)
    }

    pub fn failed_warning(&self) -> Option<String> {
        let failures: Vec<String> = self
            .bindings
            .iter()
            .filter(|binding| binding.is_failed())
            .map(|binding| {
                if binding.detail.trim().is_empty() {
                    format!("{} {}", binding.key, binding.state.label())
                } else {
                    format!(
                        "{} {}（{}）",
                        binding.key,
                        binding.state.label(),
                        binding.detail
                    )
                }
            })
            .collect();
        if failures.is_empty() {
            None
        } else {
            Some(format!(
                "全局快捷键异常：{}。按钮仍可点击，请检查占用或宿主注册日志。",
                failures.join("、")
            ))
        }
    }

    pub fn pending_notice(&self) -> Option<String> {
        let pending: Vec<&str> = self
            .bindings
            .iter()
            .filter(|binding| binding.state == HotkeyRegistration::Pending)
            .map(|binding| binding.key.as_str())
            .collect();
        if pending.is_empty() {
            None
        } else {
            Some(format!(
                "{} 尚未由宿主上报注册结果，窗口内快捷按钮可正常使用。",
                pending.join("、")
            ))
        }
    }
}

pub fn normalize_key(key: &str) -> String {
    key.trim().to_ascii_uppercase()
}

pub fn is_supported_key(key: &str) -> bool {
    action_for_key(key).is_some()
}

pub fn action_for_key(key: &str) -> Option<&'static str> {
    let normalized = normalize_key(key);
    HOTKEYS
        .into_iter()
        .find_map(|(key, action)| (key == normalized).then_some(action))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_and_lookup_agree_on_supported_actions() {
        let mut registry = HotkeyRegistry::default();
        let keys: Vec<_> = registry.bindings().iter().map(|b| b.key.as_str()).collect();
        assert_eq!(keys, ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F9"]);
        for binding in registry.bindings() {
            assert!(is_supported_key(&binding.key));
            assert_eq!(action_for_key(&binding.key), Some(binding.action.as_str()));
        }
        assert_eq!(action_for_key(" f5 "), Some("跳过当前歌曲"));
        assert_eq!(action_for_key(" f9 "), Some("隐藏 / 显示叠层"));
        assert!(!is_supported_key("F8"));
        assert!(registry.mark_registered("F8").is_err());
    }

    #[test]
    fn f9_registration_recovers_after_failure() {
        let mut registry = HotkeyRegistry::default();
        assert!(registry.pending_notice().unwrap().contains("F9"));
        registry.mark_failed(" f9 ", "已占用").unwrap();
        assert!(registry.failed_warning().unwrap().contains("F9"));
        registry.mark_registered("F9").unwrap();
        assert!(registry.get("f9").unwrap().is_registered());
        assert!(registry.failed_warning().is_none());
        assert!(!registry.pending_notice().unwrap().contains("F9"));
    }
}
