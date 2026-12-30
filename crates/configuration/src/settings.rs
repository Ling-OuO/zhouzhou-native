use std::fs;
use std::path::Path;

use serde::de::{self, Deserialize, Deserializer};
use serde::ser::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::error::ConfigurationError;

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsDocument(Value);

impl SettingsDocument {
    pub fn empty() -> Self {
        Self(Value::Object(Map::new()))
    }

    pub fn from_value(value: Value) -> Result<Self, ConfigurationError> {
        if value.is_object() {
            Ok(Self(value))
        } else {
            Err(ConfigurationError::SettingsNotObject)
        }
    }

    pub fn from_json_str(input: &str) -> Result<Self, ConfigurationError> {
        Self::from_json_slice(input.as_bytes())
    }

    pub fn from_json_slice(input: &[u8]) -> Result<Self, ConfigurationError> {
        let input = input.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(input);
        let value: Value = serde_json::from_slice(input)?;
        Self::from_value(value)
    }

    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ConfigurationError> {
        let path = path.as_ref();
        let bytes = fs::read(path).map_err(|source| ConfigurationError::Io {
            action: "reading",
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_json_slice(&bytes)
    }

    pub fn as_value(&self) -> &Value {
        &self.0
    }

    pub fn value(&self) -> &Value {
        &self.0
    }

    pub fn into_value(self) -> Value {
        self.0
    }

    pub fn as_object(&self) -> &Map<String, Value> {
        self.0
            .as_object()
            .expect("SettingsDocument always contains an object")
    }

    pub fn as_object_mut(&mut self) -> &mut Map<String, Value> {
        self.0
            .as_object_mut()
            .expect("SettingsDocument always contains an object")
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_object().get(key)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.as_object_mut().get_mut(key)
    }

    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<Value>) -> Option<Value> {
        self.as_object_mut().insert(key.into(), value.into())
    }

    pub fn to_pretty_json(&self) -> Result<String, ConfigurationError> {
        Ok(serde_json::to_string_pretty(&self.0)?)
    }
}

impl Serialize for SettingsDocument {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SettingsDocument {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        if value.is_object() {
            Ok(Self(value))
        } else {
            Err(de::Error::custom("settings document must be a JSON object"))
        }
    }
}

impl From<SettingsDocument> for Value {
    fn from(document: SettingsDocument) -> Self {
        document.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppConfig {
    pub settings: SettingsDocument,
    pub default_settings: Option<SettingsDocument>,
    pub library: Value,
}

impl AppConfig {
    pub fn new(
        settings: SettingsDocument,
        default_settings: Option<SettingsDocument>,
        library: Value,
    ) -> Result<Self, ConfigurationError> {
        validate_library(&library)?;
        Ok(Self {
            settings,
            default_settings,
            library,
        })
    }
}

pub fn empty_library() -> Value {
    serde_json::json!({ "songs": [] })
}

pub fn validate_library(value: &Value) -> Result<(), ConfigurationError> {
    let Some(object) = value.as_object() else {
        return Err(ConfigurationError::InvalidLibraryShape);
    };
    let Some(songs) = object.get("songs").and_then(Value::as_array) else {
        return Err(ConfigurationError::InvalidLibraryShape);
    };
    if songs.iter().any(|song| !song.is_object()) {
        return Err(ConfigurationError::InvalidLibraryShape);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{validate_library, SettingsDocument};

    #[test]
    fn settings_document_preserves_unknown_fields() {
        let source = r##"{
            "port": 8787,
            "layout": {"customLayer": {"x": 12, "enabled": true}},
            "style": {"futureColor": "#123456"},
            "unknownTopLevel": [1, 2, 3]
        }"##;
        let mut document = SettingsDocument::from_json_str(source).unwrap();
        assert_eq!(document.get("layout").unwrap()["customLayer"]["x"], 12);
        assert_eq!(
            document.insert("anotherUnknown", json!({"nested": "kept"})),
            None
        );
        let round_trip =
            SettingsDocument::from_json_str(&document.to_pretty_json().unwrap()).unwrap();
        assert_eq!(round_trip, document);
    }

    #[test]
    fn settings_document_rejects_non_objects() {
        assert!(SettingsDocument::from_json_str("[]").is_err());
        assert!(SettingsDocument::from_json_str("\"text\"").is_err());
    }

    #[test]
    fn library_validation_allows_unknown_fields_but_rejects_wrong_shape() {
        assert!(validate_library(&json!({
            "songs": [{"id": "s_1", "title": "晴天", "custom": {"mood": "sunny"}}],
            "futureTopLevel": true
        }))
        .is_ok());
        assert!(validate_library(&json!({"songs": "not-an-array"})).is_err());
        assert!(validate_library(&json!({"songs": ["not-an-object"]})).is_err());
        assert!(validate_library(&json!([])).is_err());
    }
}
