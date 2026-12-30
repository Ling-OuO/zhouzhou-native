use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::{
    config::{default_obs_config_path, load_obs_config, ObsClientConfig},
    overlay::{
        compute_fit_geometry, compute_fit_transform, find_overlay_item, FitOverlayResult,
        OverlayBounds, OverlayFitError, OverlayFitSkipped,
    },
    protocol::{ObsRpc, WebSocketObsRpc},
    ObsError, OVERLAY_SOURCE,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObsStatus {
    pub reachable: bool,
    pub scene: Option<String>,
    pub overlay: bool,
    pub overlay_size: Option<[i64; 2]>,
    pub vcam: bool,
    pub error: Option<String>,
}

impl ObsStatus {
    fn unreachable(error: Option<String>) -> Self {
        Self {
            error,
            ..Self::default()
        }
    }

    /// Projects the status into the exact object shape used by the legacy
    /// `/health` endpoint.
    pub fn to_legacy_json(&self) -> Value {
        if !self.reachable {
            return match &self.error {
                Some(error) => json!({"reachable": false, "error": error}),
                None => json!({"reachable": false}),
            };
        }
        json!({
            "reachable": true,
            "scene": self.scene,
            "overlay": self.overlay,
            "overlaySize": self.overlay_size,
            "vcam": self.vcam,
        })
    }
}

#[derive(Clone)]
pub struct ObsClient {
    rpc: Arc<dyn ObsRpc>,
    timeout: std::time::Duration,
    overlay_url: String,
    last_applied: Arc<Mutex<Option<String>>>,
}

impl ObsClient {
    pub fn new(config: ObsClientConfig) -> Self {
        let timeout = config.request_timeout;
        let overlay_url = config.overlay_url.clone();
        let rpc = WebSocketObsRpc::new(config);
        Self {
            rpc: Arc::new(rpc),
            timeout,
            overlay_url,
            last_applied: Arc::new(Mutex::new(None)),
        }
    }

    pub fn from_rpc(
        rpc: Arc<dyn ObsRpc>,
        timeout: std::time::Duration,
        overlay_url: impl Into<String>,
    ) -> Self {
        Self {
            rpc,
            timeout,
            overlay_url: overlay_url.into(),
            last_applied: Arc::new(Mutex::new(None)),
        }
    }

    pub fn discover(overlay_url: Option<&str>) -> Result<Option<Self>, ObsError> {
        let Some(path) = default_obs_config_path() else {
            return Ok(None);
        };
        if !path.exists() {
            return Ok(None);
        }
        let file = load_obs_config(&path)?;
        if !file.server_enabled {
            return Ok(None);
        }
        let fallback_url = overlay_url.unwrap_or(crate::config::DEFAULT_OVERLAY_URL);
        Ok(Some(Self::new(ObsClientConfig::from_file(
            file,
            fallback_url,
        ))))
    }

    pub async fn clear_last_applied(&self) {
        *self.last_applied.lock().await = None;
    }

    async fn rpc(&self, request_type: &str, data: Value) -> Result<Value, ObsError> {
        self.rpc.request(request_type, data, self.timeout).await
    }

    pub async fn status(&self) -> ObsStatus {
        match self.try_status().await {
            Ok(status) => status,
            Err(error) => ObsStatus::unreachable(Some(short_error(&error))),
        }
    }

    async fn try_status(&self) -> Result<ObsStatus, ObsError> {
        let scene_list = self.rpc("GetSceneList", json!({})).await?;
        let scene = scene_list
            .get("currentProgramSceneName")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ObsError::Protocol("OBS did not return the current program scene".to_string())
            })?
            .to_string();
        let item_list = self
            .rpc("GetSceneItemList", json!({ "sceneName": scene }))
            .await?;
        let item = find_overlay_item(&item_list).map(|(_, item)| item);
        let overlay_size = item
            .as_ref()
            .and_then(|item| item.get("sceneItemTransform"))
            .and_then(|transform| {
                let width = zhouzhou_domain::js::number(transform.get("width"));
                let height = zhouzhou_domain::js::number(transform.get("height"));
                (width.is_finite() && height.is_finite()).then_some([
                    zhouzhou_domain::js::round(width) as i64,
                    zhouzhou_domain::js::round(height) as i64,
                ])
            });
        let vcam = self
            .rpc("GetVirtualCamStatus", json!({}))
            .await?
            .get("outputActive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(ObsStatus {
            reachable: true,
            scene: Some(scene),
            overlay: item.is_some(),
            overlay_size,
            vcam,
            error: None,
        })
    }

    pub async fn fit_overlay_source(
        &self,
        bounds: OverlayBounds,
        pad: f64,
    ) -> Result<Option<FitOverlayResult>, ObsError> {
        if bounds.w == 0.0 || bounds.h == 0.0 || !bounds.w.is_finite() || !bounds.h.is_finite() {
            return Ok(None);
        }
        let mut last_applied = self.last_applied.lock().await;
        let video = self.rpc("GetVideoSettings", json!({})).await?;
        let canvas_width = zhouzhou_domain::js::number(video.get("baseWidth"));
        let canvas_height = zhouzhou_domain::js::number(video.get("baseHeight"));
        let Some(geometry) = compute_fit_geometry(bounds, canvas_width, canvas_height, pad) else {
            return Ok(None);
        };
        let key = format!(
            "{},{},{},{},crop",
            geometry.x, geometry.y, geometry.w, geometry.h
        );
        if last_applied.as_deref() == Some(key.as_str()) {
            return Ok(Some(FitOverlayResult::Skipped(OverlayFitSkipped {
                skipped: true,
                x: geometry.x,
                y: geometry.y,
                w: geometry.w,
                h: geometry.h,
            })));
        }
        if bounds.w > canvas_width || bounds.h > canvas_height {
            return Ok(Some(FitOverlayResult::Error(OverlayFitError {
                error: "bounds larger than canvas".to_string(),
                bounds: Some(bounds),
            })));
        }

        let scene_list = self.rpc("GetSceneList", json!({})).await?;
        let scene = scene_list
            .get("currentProgramSceneName")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ObsError::Protocol("OBS did not return the current program scene".to_string())
            })?
            .to_string();

        let current_input = self
            .rpc("GetInputSettings", json!({ "inputName": OVERLAY_SOURCE }))
            .await
            .ok();
        let input_matches = current_input
            .as_ref()
            .and_then(|value| value.get("inputSettings"))
            .is_some_and(|settings| {
                settings.get("url").and_then(Value::as_str) == Some(self.overlay_url.as_str())
                    && zhouzhou_domain::js::number(settings.get("width")) == canvas_width
                    && zhouzhou_domain::js::number(settings.get("height")) == canvas_height
            });
        if !input_matches {
            self.rpc(
                "SetInputSettings",
                json!({
                    "inputName": OVERLAY_SOURCE,
                    "inputSettings": {
                        "url": self.overlay_url,
                        "width": canvas_width,
                        "height": canvas_height,
                    },
                    "overlay": true,
                }),
            )
            .await?;
        }

        let items = self
            .rpc("GetSceneItemList", json!({ "sceneName": scene }))
            .await?;
        let Some((_, item)) = find_overlay_item(&items) else {
            return Ok(Some(FitOverlayResult::Error(OverlayFitError {
                error: "source not in scene".to_string(),
                bounds: None,
            })));
        };
        let scene_item_id = item
            .get("sceneItemId")
            .cloned()
            .ok_or_else(|| ObsError::Protocol("overlay scene item has no ID".to_string()))?;
        let transform = match item
            .get("sceneItemTransform")
            .filter(|value| !value.is_null())
        {
            Some(transform) => transform.clone(),
            None => self
                .rpc(
                    "GetSceneItemTransform",
                    json!({ "sceneName": scene, "sceneItemId": scene_item_id }),
                )
                .await?
                .get("sceneItemTransform")
                .cloned()
                .ok_or_else(|| {
                    ObsError::Protocol("OBS did not return the scene item transform".to_string())
                })?,
        };
        let (fit, mut request) =
            compute_fit_transform(geometry, canvas_width, canvas_height, &transform);
        request["sceneName"] = Value::String(scene);
        request["sceneItemId"] = scene_item_id;
        self.rpc("SetSceneItemTransform", request).await?;
        *last_applied = Some(key);
        Ok(Some(FitOverlayResult::Applied(fit)))
    }

    pub async fn set_input_url(&self, url: &str) -> Result<(), ObsError> {
        self.rpc(
            "SetInputSettings",
            json!({
                "inputName": OVERLAY_SOURCE,
                "inputSettings": { "url": url },
                "overlay": true,
            }),
        )
        .await
        .map(|_| ())
    }
}

pub async fn probe_obs() -> ObsStatus {
    match ObsClient::discover(None) {
        Ok(Some(client)) => client.status().await,
        Ok(None) => ObsStatus::default(),
        Err(error) => ObsStatus::unreachable(Some(short_error(&error))),
    }
}

fn short_error(error: &ObsError) -> String {
    let text = error.to_string();
    text.chars().take(60).collect()
}
