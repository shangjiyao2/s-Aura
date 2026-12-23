use super::{GestureCapture, GestureConfig};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GestureBinding {
    pub app_id: String,
    pub app_name: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureExecution {
    pub capture_id: String,
    pub label: Option<String>,
    pub app_id: Option<String>,
    pub app_name: Option<String>,
    pub status: String,
    pub error: Option<String>,
}

pub(super) fn plan(
    config: &GestureConfig,
    registered: bool,
    capture: &GestureCapture,
) -> Option<GestureExecution> {
    if !config.enabled || !config.auto_execute || !registered {
        return None;
    }
    let label = capture.recognition.label.clone();
    let binding = label.as_ref().and_then(|label| config.bindings.get(label));
    let status = if capture.recognition.status != "matched" || label.is_none() {
        if capture.recognition.status == "ambiguous" {
            "ambiguous"
        } else {
            "unmatched"
        }
    } else if binding.is_none() {
        "unbound"
    } else {
        "pending"
    };
    Some(GestureExecution {
        capture_id: capture.id.clone(),
        label,
        app_id: binding.map(|item| item.app_id.clone()),
        app_name: binding.map(|item| item.app_name.clone()),
        status: status.into(),
        error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gestures::GestureRecognition;
    fn capture(status: &str, label: Option<&str>) -> GestureCapture {
        GestureCapture {
            id: "capture-id".into(),
            points: Vec::new(),
            duration_ms: 100,
            recognition: GestureRecognition {
                status: status.into(),
                label: label.map(String::from),
                candidates: Vec::new(),
            },
        }
    }
    #[test]
    fn automatic_execution_requires_enabled_registered_reliable_bound_capture() {
        let mut config = GestureConfig::default();
        let reliable = capture("matched", Some("C"));
        assert!(plan(&config, true, &reliable).is_none());
        config.enabled = true;
        config.auto_execute = true;
        assert!(plan(&config, false, &reliable).is_none());
        assert_eq!(plan(&config, true, &reliable).unwrap().status, "unbound");
        config.bindings.insert(
            "C".into(),
            GestureBinding {
                app_id: "app-id".into(),
                app_name: "Example".into(),
            },
        );
        assert_eq!(
            plan(&config, true, &capture("ambiguous", None))
                .unwrap()
                .status,
            "ambiguous"
        );
        assert_eq!(
            plan(&config, true, &capture("unmatched", None))
                .unwrap()
                .status,
            "unmatched"
        );
        let pending = plan(&config, true, &reliable).unwrap();
        assert_eq!(pending.status, "pending");
        assert_eq!(pending.app_id.as_deref(), Some("app-id"));
        assert_eq!(pending.capture_id, "capture-id");
        config.auto_execute = false;
        assert!(plan(&config, true, &reliable).is_none());
    }
}
