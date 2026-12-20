//! Reconcile the cached launcher with newer local confirmations. Never turn
//! this display-only value into a create argument (which would pin the draft).
use serde_json::Value;

#[derive(Default, serde::Deserialize)]
pub struct LaunchPins {
    // Ignore session readings, including picks made for one conversation only.
    defaults: std::collections::HashMap<String, Value>,
}

impl LaunchPins {
    pub fn preview(&self, row: &Value, project: &str) -> Value {
        let mut preview = row.clone();
        if let Some(fields) = row["projectLaunchDefaults"][project].as_object() {
            for key in [
                "defaultModel",
                "defaultModelLabel",
                "defaultEffort",
                "defaultEffortLabel",
                "fixedLaunchModel",
                "modelPinFamily",
                "modelPinRecordedAt",
            ] {
                preview[key] = fields.get(key).cloned().unwrap_or(Value::Null);
            }
        }
        let Some(family) = preview["modelPinFamily"].as_str() else {
            return preview;
        };
        let Some(saved) = self.defaults.get(family) else {
            return preview;
        };
        if saved["recordedAt"].as_str() <= preview["modelPinRecordedAt"].as_str() {
            return preview;
        }
        let pin = &saved["pin"];
        if pin["model"]
            .as_str()
            .is_some_and(|model| !super::catalog::is_placeholder_model_value(model))
        {
            for (key, field) in [
                ("defaultModel", "model"),
                ("defaultModelLabel", "modelLabel"),
                ("defaultEffort", "effort"),
                ("defaultEffortLabel", "effortLabel"),
            ] {
                preview[key] = pin[field].clone();
            }
        }
        preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn first_frame_names_only_known_models_and_keeps_the_picker_enabled() {
        use crate::{ChatContext, ChatCore, Event, StartConfig};
        for (model, label) in [
            (None, "Model"),
            (Some("haiku"), "Haiku"),
            (Some("sonnet"), "Sonnet"),
        ] {
            let mut core = ChatCore::new();
            let mut initial = json!({"agent":"claude","sessionAgentId":"claude"});
            if let Some(value) = model {
                initial["selectedOptions"] =
                    json!({"model":{"value":value,"label":label,"source":"launch"}});
            }
            core.handle(
                Event::Start(Box::new(StartConfig {
                    client_id: "staged".into(),
                    project_id: "staged".into(),
                    session_id: "staged".into(),
                    initial_presentation: Some(initial),
                    ..Default::default()
                })),
                ChatContext::default(),
            );
            // The staged host supplies both events synchronously before drawing.
            core.handle(
                Event::ComposerBootRead(Box::new(crate::ComposerBootRead {
                    session_key: "staged".into(),
                    client_id: "staged".into(),
                    ..Default::default()
                })),
                ChatContext::default(),
            );
            let options = super::super::options::compute_native_chat_options(
                core.state(),
                &ChatContext::default(),
            );
            assert!(options.can_pick_model);
            let document = serde_json::to_value(core.document()).unwrap();
            let pill = &document["modelMenu"]["pill"];
            assert!(pill["label"].as_str().unwrap().starts_with(label), "{pill}");
            assert!(options
                .option_labels
                .model_display
                .unwrap()
                .starts_with(label));
        }
    }

    #[test]
    fn newer_pick_replaces_only_its_family_and_never_a_project_or_settings_pin() {
        let pins: LaunchPins = serde_json::from_value(json!({
            "defaults":{"claude":{"recordedAt":"2","pin":{"model":"haiku"}}},
            "sessions":{"one":{"pin":{"model":"opus"}}}
        }))
        .unwrap();
        let row = json!({"modelPinFamily":"claude","defaultModel":"sonnet","defaultModelLabel":"Sonnet","modelPinRecordedAt":"1",
            "projectLaunchDefaults":{"fixed":{"fixedLaunchModel":true,"defaultModel":"opus"}}});
        let preview = pins.preview(&row, "regular");
        assert_eq!(preview["defaultModel"], "haiku");
        assert!(preview["defaultModelLabel"].is_null());
        assert_eq!(pins.preview(&row, "fixed")["defaultModel"], "opus");
        for fixed in [
            json!({"defaultModel":"settings"}),
            json!({"modelPinFamily":"codex","defaultModel":"sol"}),
            json!({"modelPinFamily":"claude","modelPinRecordedAt":"2"}),
        ] {
            assert_eq!(pins.preview(&fixed, "regular"), fixed);
        }
    }
}
