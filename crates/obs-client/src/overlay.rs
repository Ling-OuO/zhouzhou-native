use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use zhouzhou_domain::js;

use crate::OVERLAY_SOURCE;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayBounds {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayGeometry {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OverlayFit {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    #[serde(rename = "positionX")]
    pub position_x: i64,
    #[serde(rename = "positionY")]
    pub position_y: i64,
    #[serde(rename = "offsetX")]
    pub offset_x: i64,
    #[serde(rename = "offsetY")]
    pub offset_y: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OverlayFitSkipped {
    pub skipped: bool,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OverlayFitError {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<OverlayBounds>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum FitOverlayResult {
    Applied(OverlayFit),
    Skipped(OverlayFitSkipped),
    Error(OverlayFitError),
}

pub fn compute_fit_geometry(
    bounds: OverlayBounds,
    canvas_width: f64,
    canvas_height: f64,
    pad: f64,
) -> Option<OverlayGeometry> {
    if !canvas_width.is_finite()
        || !canvas_height.is_finite()
        || canvas_width == 0.0
        || canvas_height == 0.0
        || !bounds.x.is_finite()
        || !bounds.y.is_finite()
        || !bounds.w.is_finite()
        || !bounds.h.is_finite()
        || !pad.is_finite()
        || bounds.w == 0.0
        || bounds.h == 0.0
    {
        return None;
    }
    let scale_x = canvas_width / 1080.0;
    let scale_y = canvas_height / 1920.0;
    let x = js::round((bounds.x - pad) * scale_x).max(0.0) as i64;
    let y = js::round((bounds.y - pad) * scale_y).max(0.0) as i64;
    let width = js::round((bounds.w + pad * 2.0) * scale_x).min(canvas_width - x as f64) as i64;
    let height = js::round((bounds.h + pad * 2.0) * scale_y).min(canvas_height - y as f64) as i64;
    Some(OverlayGeometry {
        x,
        y,
        w: width,
        h: height,
    })
}

pub fn compute_fit_transform(
    geometry: OverlayGeometry,
    canvas_width: f64,
    canvas_height: f64,
    transform: &Value,
) -> (OverlayFit, Value) {
    let object = transform.as_object();
    let position_x = js_number_or_zero(object.and_then(|value| value.get("positionX")));
    let position_y = js_number_or_zero(object.and_then(|value| value.get("positionY")));
    let crop_left = js_number_or_zero(object.and_then(|value| value.get("cropLeft")));
    let crop_top = js_number_or_zero(object.and_then(|value| value.get("cropTop")));
    let offset_x = js::round(position_x - crop_left) as i64;
    let offset_y = js::round(position_y - crop_top) as i64;

    let crop_x = geometry.x.max(0);
    let crop_y = geometry.y.max(0);
    let crop_right = (canvas_width - (geometry.x as f64 + geometry.w as f64))
        .max(0.0)
        .round() as i64;
    let crop_bottom = (canvas_height - (geometry.y as f64 + geometry.h as f64))
        .max(0.0)
        .round() as i64;
    let alignment = match object.and_then(|value| value.get("alignment")) {
        None | Some(Value::Null) => 5.0,
        Some(value) => js::number(Some(value)),
    };
    let alignment_value = if alignment.is_finite() && alignment.fract() == 0.0 {
        json!(alignment as i64)
    } else if alignment.is_finite() {
        json!(alignment)
    } else {
        json!(5)
    };
    let request = json!({
        "sceneName": null,
        "sceneItemId": null,
        "sceneItemTransform": {
            "positionX": geometry.x + offset_x,
            "positionY": geometry.y + offset_y,
            "alignment": alignment_value,
            "boundsType": "OBS_BOUNDS_NONE",
            "scaleX": 1,
            "scaleY": 1,
            "cropLeft": crop_x,
            "cropTop": crop_y,
            "cropRight": crop_right,
            "cropBottom": crop_bottom,
        }
    });
    let fit = OverlayFit {
        x: geometry.x,
        y: geometry.y,
        w: geometry.w,
        h: geometry.h,
        position_x: geometry.x + offset_x,
        position_y: geometry.y + offset_y,
        offset_x,
        offset_y,
    };
    (fit, request)
}

fn js_number_or_zero(value: Option<&Value>) -> f64 {
    let number = js::number(value);
    if number.is_finite() {
        number
    } else {
        0.0
    }
}

pub(crate) fn find_overlay_item(response: &Value) -> Option<(&Map<String, Value>, Value)> {
    let items = response.get("sceneItems")?.as_array()?;
    let item = items
        .iter()
        .find(|item| item.get("sourceName").and_then(Value::as_str) == Some(OVERLAY_SOURCE))?;
    Some((item.as_object()?, item.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_geometry_matches_legacy_fit_formula() {
        let geometry = compute_fit_geometry(
            OverlayBounds {
                x: 100.0,
                y: 200.0,
                w: 500.0,
                h: 800.0,
            },
            1080.0,
            1920.0,
            24.0,
        )
        .unwrap();
        assert_eq!(
            geometry,
            OverlayGeometry {
                x: 76,
                y: 176,
                w: 548,
                h: 848
            }
        );
    }

    #[test]
    fn transform_preserves_user_drag_offsets_and_alignment() {
        let geometry = OverlayGeometry {
            x: 100,
            y: 200,
            w: 500,
            h: 800,
        };
        let current = json!({
            "positionX": 115.4,
            "positionY": 240.0,
            "cropLeft": 10.0,
            "cropTop": 20.0,
            "alignment": 7
        });
        let (fit, request) = compute_fit_transform(geometry, 1080.0, 1920.0, &current);
        assert_eq!(fit.offset_x, 105);
        assert_eq!(fit.offset_y, 220);
        assert_eq!(fit.position_x, 205);
        assert_eq!(fit.position_y, 420);
        let transform = &request["sceneItemTransform"];
        assert_eq!(transform["cropLeft"], 100);
        assert_eq!(transform["cropTop"], 200);
        assert_eq!(transform["cropRight"], 480);
        assert_eq!(transform["cropBottom"], 920);
        assert_eq!(transform["alignment"], 7.0);
    }
}
