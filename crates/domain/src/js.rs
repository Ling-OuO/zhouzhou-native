//! Small helpers matching JavaScript semantics where event payloads may be loose.

use serde_json::Value;

pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value
            .as_f64()
            .is_some_and(|number| number != 0.0 && !number.is_nan()),
        Some(Value::String(value)) => !value.is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
    }
}

pub fn string(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(value)) => value.clone(),
        Some(Value::Bool(value)) => value.to_string(),
        Some(Value::Number(value)) => value.to_string(),
        Some(Value::Array(values)) => values
            .iter()
            .map(|item| string(Some(item)))
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_string(),
    }
}

pub fn number(value: Option<&Value>) -> f64 {
    match value {
        None => 0.0,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(true)) => 1.0,
        Some(Value::Bool(false)) => 0.0,
        Some(Value::Number(value)) => value.as_f64().unwrap_or(0.0),
        Some(Value::String(value)) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                0.0
            } else {
                trimmed.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
        Some(Value::Array(values)) => {
            if values.is_empty() {
                0.0
            } else {
                match &values[0] {
                    Value::Null => 0.0,
                    other => number(Some(other)),
                }
            }
        }
        Some(Value::Object(_)) => f64::NAN,
    }
}

pub fn optional_number(value: Option<&Value>) -> Option<f64> {
    match value {
        None | Some(Value::Null) => None,
        other => Some(number(other)),
    }
}

pub fn slice_utf16(value: &str, limit: usize) -> String {
    let units: Vec<u16> = value.encode_utf16().collect();
    if units.len() <= limit {
        return value.to_string();
    }
    String::from_utf16_lossy(&units[..limit])
}

pub fn round(value: f64) -> f64 {
    (value + 0.5).floor()
}

pub fn base36(mut value: u64) -> String {
    if value == 0 {
        return "0".to_string();
    }
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut result = Vec::new();
    while value > 0 {
        result.push(DIGITS[(value % 36) as usize] as char);
        value /= 36;
    }
    result.iter().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn slice_counts_utf16_units() {
        assert_eq!(slice_utf16("一二三四", 2), "一二");
        assert_eq!(slice_utf16("😀😀", 2), "😀");
    }

    #[test]
    fn number_matches_common_js_coercions() {
        assert_eq!(number(Some(&json!(" 12.5 "))), 12.5);
        assert_eq!(number(Some(&json!(true))), 1.0);
        assert_eq!(number(Some(&json!([]))), 0.0);
        assert!(number(Some(&json!({}))).is_nan());
    }
}
