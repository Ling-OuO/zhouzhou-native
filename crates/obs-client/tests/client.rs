use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use serde_json::{json, Value};
use zhouzhou_obs_client::{
    FitOverlayResult, ObsClient, ObsError, ObsRpc, OverlayBounds, OVERLAY_SOURCE,
};

#[derive(Default)]
struct MockState {
    replies: VecDeque<(String, Result<Value, ObsError>)>,
    requests: Vec<(String, Value)>,
}

struct MockRpc {
    state: Mutex<MockState>,
}

impl MockRpc {
    fn new(replies: impl IntoIterator<Item = (&'static str, Result<Value, ObsError>)>) -> Self {
        Self {
            state: Mutex::new(MockState {
                replies: replies
                    .into_iter()
                    .map(|(name, reply)| (name.to_string(), reply))
                    .collect(),
                requests: Vec::new(),
            }),
        }
    }

    fn requests(&self) -> Vec<(String, Value)> {
        self.state.lock().unwrap().requests.clone()
    }
}

#[async_trait]
impl ObsRpc for MockRpc {
    async fn request(
        &self,
        request_type: &str,
        request_data: Value,
        _timeout: Duration,
    ) -> Result<Value, ObsError> {
        let mut state = self.state.lock().unwrap();
        state
            .requests
            .push((request_type.to_string(), request_data));
        let (expected, reply) = state
            .replies
            .pop_front()
            .expect("test gave no reply for an OBS request");
        assert_eq!(expected, request_type);
        reply
    }
}

fn overlay_item(transform: Value) -> Value {
    json!({
        "sceneItems": [{
            "sourceName": OVERLAY_SOURCE,
            "sceneItemId": 12,
            "sceneItemTransform": transform,
        }]
    })
}

#[tokio::test]
async fn status_matches_legacy_health_shape() {
    let rpc = Arc::new(MockRpc::new([
        (
            "GetSceneList",
            Ok(json!({"currentProgramSceneName": "主场景"})),
        ),
        (
            "GetSceneItemList",
            Ok(overlay_item(json!({"width": 501.6, "height": 800.4}))),
        ),
        ("GetVirtualCamStatus", Ok(json!({"outputActive": true}))),
    ]));
    let client = ObsClient::from_rpc(
        rpc.clone(),
        Duration::from_secs(1),
        "http://127.0.0.1:8787/overlay",
    );
    let status = client.status().await;
    assert!(status.reachable);
    assert_eq!(status.scene.as_deref(), Some("主场景"));
    assert!(status.overlay);
    assert_eq!(status.overlay_size, Some([502, 800]));
    assert!(status.vcam);
    assert_eq!(status.error, None);
    assert_eq!(
        status.to_legacy_json(),
        json!({
            "reachable": true,
            "scene": "主场景",
            "overlay": true,
            "overlaySize": [502, 800],
            "vcam": true
        })
    );
    let requests = rpc.requests();
    assert_eq!(
        requests[1],
        (
            "GetSceneItemList".to_string(),
            json!({"sceneName": "主场景"})
        )
    );
}

#[tokio::test]
async fn fit_updates_input_and_preserves_drag_offsets_with_legacy_sequence() {
    let current_transform = json!({
        "positionX": 115.0,
        "positionY": 240.0,
        "cropLeft": 10.0,
        "cropTop": 20.0,
        "alignment": 5
    });
    let rpc = Arc::new(MockRpc::new([
        (
            "GetVideoSettings",
            Ok(json!({"baseWidth": 1080, "baseHeight": 1920})),
        ),
        (
            "GetSceneList",
            Ok(json!({"currentProgramSceneName": "主场景"})),
        ),
        (
            "GetInputSettings",
            Ok(json!({"inputSettings": {
                "url": "http://127.0.0.1:8787/overlay",
                "width": 1080,
                "height": 1920
            }})),
        ),
        ("GetSceneItemList", Ok(overlay_item(current_transform))),
        ("SetSceneItemTransform", Ok(json!({}))),
    ]));
    let client = ObsClient::from_rpc(
        rpc.clone(),
        Duration::from_secs(1),
        "http://127.0.0.1:8787/overlay",
    );
    let bounds = OverlayBounds {
        x: 100.0,
        y: 200.0,
        w: 500.0,
        h: 800.0,
    };
    let result = client
        .fit_overlay_source(bounds, 24.0)
        .await
        .unwrap()
        .unwrap();
    match result {
        FitOverlayResult::Applied(applied) => {
            assert_eq!(
                (applied.x, applied.y, applied.w, applied.h),
                (76, 176, 548, 848)
            );
            assert_eq!((applied.offset_x, applied.offset_y), (105, 220));
            assert_eq!((applied.position_x, applied.position_y), (181, 396));
        }
        other => panic!("expected applied fit, got {other:?}"),
    }
    let requests = rpc.requests();
    assert_eq!(
        requests
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "GetVideoSettings",
            "GetSceneList",
            "GetInputSettings",
            "GetSceneItemList",
            "SetSceneItemTransform"
        ]
    );
    let transform = &requests[4].1["sceneItemTransform"];
    assert_eq!(requests[4].1["sceneName"], "主场景");
    assert_eq!(requests[4].1["sceneItemId"], 12);
    assert_eq!(transform["cropLeft"], 76);
    assert_eq!(transform["cropTop"], 176);
    assert_eq!(transform["cropRight"], 456);
    assert_eq!(transform["cropBottom"], 896);
    assert_eq!(transform["positionX"], 181);
    assert_eq!(transform["positionY"], 396);
    assert_eq!(transform["alignment"], 5);
    assert_eq!(transform["boundsType"], "OBS_BOUNDS_NONE");
}

#[tokio::test]
async fn fit_is_skipped_for_same_key_and_sets_wrong_browser_input() {
    let rpc = Arc::new(MockRpc::new([
        (
            "GetVideoSettings",
            Ok(json!({"baseWidth": 1080, "baseHeight": 1920})),
        ),
        ("GetSceneList", Ok(json!({"currentProgramSceneName": "S"}))),
        (
            "GetInputSettings",
            Ok(json!({"inputSettings": {
                "url": "http://127.0.0.1:9999/overlay",
                "width": 1080,
                "height": 1920
            }})),
        ),
        ("SetInputSettings", Ok(json!({}))),
        (
            "GetSceneItemList",
            Ok(overlay_item(json!({
                "positionX": 0,
                "positionY": 0,
                "cropLeft": 0,
                "cropTop": 0
            }))),
        ),
        ("SetSceneItemTransform", Ok(json!({}))),
        (
            "GetVideoSettings",
            Ok(json!({"baseWidth": 1080, "baseHeight": 1920})),
        ),
    ]));
    let client = ObsClient::from_rpc(
        rpc.clone(),
        Duration::from_secs(1),
        "http://127.0.0.1:8787/overlay",
    );
    let bounds = OverlayBounds {
        x: 100.0,
        y: 200.0,
        w: 500.0,
        h: 800.0,
    };
    assert!(matches!(
        client
            .fit_overlay_source(bounds, 24.0)
            .await
            .unwrap()
            .unwrap(),
        FitOverlayResult::Applied(_)
    ));
    assert_eq!(
        rpc.requests()[3],
        (
            "SetInputSettings".to_string(),
            json!({
                "inputName": OVERLAY_SOURCE,
                "inputSettings": {
                    "url": "http://127.0.0.1:8787/overlay",
                    "width": 1080.0,
                    "height": 1920.0
                },
                "overlay": true
            })
        )
    );
    let repeated = client
        .fit_overlay_source(bounds, 24.0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        repeated,
        FitOverlayResult::Skipped(zhouzhou_obs_client::OverlayFitSkipped {
            skipped: true,
            x: 76,
            y: 176,
            w: 548,
            h: 848,
        })
    );
    assert_eq!(
        rpc.requests().len(),
        7,
        "repeat only queried video settings"
    );
}

#[tokio::test]
async fn oversized_bounds_error_before_touching_scene() {
    let rpc = Arc::new(MockRpc::new([(
        "GetVideoSettings",
        Ok(json!({"baseWidth": 1080, "baseHeight": 1920})),
    )]));
    let client = ObsClient::from_rpc(
        rpc.clone(),
        Duration::from_secs(1),
        "http://127.0.0.1:8787/overlay",
    );
    let bounds = OverlayBounds {
        x: 0.0,
        y: 0.0,
        w: 1081.0,
        h: 100.0,
    };
    let result = client.fit_overlay_source(bounds, 24.0).await.unwrap();
    assert!(matches!(
        result,
        Some(FitOverlayResult::Error(ref error))
            if error.error == "bounds larger than canvas" && error.bounds == Some(bounds)
    ));
    assert_eq!(rpc.requests().len(), 1);
}

#[tokio::test]
async fn missing_source_and_failed_transform_do_not_cache_success() {
    let failed = ObsError::RequestFailed {
        code: 600,
        comment: "no item".to_string(),
    };
    let rpc = Arc::new(MockRpc::new([
        (
            "GetVideoSettings",
            Ok(json!({"baseWidth": 1080, "baseHeight": 1920})),
        ),
        ("GetSceneList", Ok(json!({"currentProgramSceneName": "S"}))),
        (
            "GetInputSettings",
            Ok(json!({"inputSettings": {
                "url": "http://127.0.0.1:8787/overlay",
                "width": 1080,
                "height": 1920
            }})),
        ),
        ("GetSceneItemList", Ok(json!({"sceneItems": []}))),
        // retry sequence
        (
            "GetVideoSettings",
            Ok(json!({"baseWidth": 1080, "baseHeight": 1920})),
        ),
        ("GetSceneList", Ok(json!({"currentProgramSceneName": "S"}))),
        (
            "GetInputSettings",
            Ok(json!({"inputSettings": {
                "url": "http://127.0.0.1:8787/overlay",
                "width": 1080,
                "height": 1920
            }})),
        ),
        (
            "GetSceneItemList",
            Ok(overlay_item(json!({"positionX": 0}))),
        ),
        ("SetSceneItemTransform", Err(failed.clone())),
    ]));
    let client = ObsClient::from_rpc(
        rpc.clone(),
        Duration::from_secs(1),
        "http://127.0.0.1:8787/overlay",
    );
    let bounds = OverlayBounds {
        x: 10.0,
        y: 20.0,
        w: 300.0,
        h: 400.0,
    };
    assert!(matches!(
        client.fit_overlay_source(bounds, 24.0).await.unwrap().unwrap(),
        FitOverlayResult::Error(ref error) if error.error == "source not in scene"
    ));
    // Because the first attempt failed, a real retry must execute instead of
    // returning a cached skip. Give it enough mocked responses for the RPC to
    // fail at SetSceneItemTransform.
    let with_transform = MockRpc::new([
        (
            "GetVideoSettings",
            Ok(json!({"baseWidth": 1080, "baseHeight": 1920})),
        ),
        ("GetSceneList", Ok(json!({"currentProgramSceneName": "S"}))),
        (
            "GetInputSettings",
            Ok(json!({"inputSettings": {
                "url": "http://127.0.0.1:8787/overlay",
                "width": 1080,
                "height": 1920
            }})),
        ),
        (
            "GetSceneItemList",
            Ok(overlay_item(json!({"positionX": 0}))),
        ),
        ("SetSceneItemTransform", Err(failed.clone())),
    ]);
    let second = ObsClient::from_rpc(
        Arc::new(with_transform),
        Duration::from_secs(1),
        "http://127.0.0.1:8787/overlay",
    );
    assert_eq!(
        second.fit_overlay_source(bounds, 24.0).await.unwrap_err(),
        failed
    );
}

#[tokio::test]
async fn status_returns_safe_error_when_obs_is_unreachable() {
    let rpc = Arc::new(MockRpc::new([("GetSceneList", Err(ObsError::Connection))]));
    let client = ObsClient::from_rpc(rpc, Duration::from_secs(1), "http://127.0.0.1:8787/overlay");
    let status = client.status().await;
    assert!(!status.reachable);
    assert_eq!(
        status.error.as_deref(),
        Some("OBS WebSocket connection failed")
    );
    assert_eq!(
        status.to_legacy_json(),
        json!({"reachable": false, "error": "OBS WebSocket connection failed"})
    );
}
