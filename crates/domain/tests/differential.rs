use serde_json::Value;
use zhouzhou_domain::{derive_timers, fold, StoredEvent};

#[test]
fn rust_reducer_matches_pinned_javascript_baseline() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/compatibility/differential_fixture.json"
    ))
    .expect("valid fixture json");
    let cases = fixture.as_array().expect("fixture is an array");
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let events: Vec<StoredEvent> =
            serde_json::from_value(case["events"].clone()).expect("valid events");
        let settings = case["settings"].clone();
        let now = case["now"].as_i64().unwrap();
        let state = fold(&events, settings, None);
        let actual = serde_json::json!({
            "state": state,
            "timers": derive_timers(&state, now)
        });
        assert_eq!(actual, case["expected"], "differential case failed: {name}");
    }
}
