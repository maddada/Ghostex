//! The Themes page's community themes in the preview binary: with
//! `GHOSTEX_NATIVE_MODAL_DEMO_THEME_ENV` set to a test server's env.sh, `/api/theme` goes to that
//! test gxserver (its community catalog, Apply, Undo and Submit; the page starts on that server's
//! settings and reads them back after each change of the look), and
//! `GHOSTEX_NATIVE_MODAL_DEMO_WINDOW_PICTURE` names the PNG Submit uses as the window's picture.
use serde_json::{Value, json};

const THEME_ENV: &str = "GHOSTEX_NATIVE_MODAL_DEMO_THEME_ENV";
const WINDOW_PICTURE: &str = "GHOSTEX_NATIVE_MODAL_DEMO_WINDOW_PICTURE";

pub(super) fn forwards(path: &str) -> bool {
    path == "/api/theme" && std::env::var(THEME_ENV).is_ok()
}

/// `path` on the test gxserver; blocks, so call it off the main thread.
pub(super) fn forward(path: &str, params: &Value) -> Result<Value, String> {
    forward_with(THEME_ENV, path, params)
}

/// `path` on the test gxserver whose env.sh the variable `env_name` names; blocks.
pub(super) fn forward_with(env_name: &str, path: &str, params: &Value) -> Result<Value, String> {
    let env_file = std::env::var(env_name).map_err(|_| format!("Set {env_name}."))?;
    let body = json!({ "protocolVersion": 1, "params": params }).to_string();
    let output = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(r#". "$1" && exec curl -s -X POST -H "Authorization: Bearer $(cat "$GHOSTEX_GXSERVER_AUTH_TOKEN_FILE")" -H 'content-type: application/json' --data-binary "$2" "$GHOSTEX_GXSERVER_BASE_URL$3""#)
        .arg("sh")
        .arg(&env_file)
        .arg(&body)
        .arg(path)
        .output()
        .map_err(|error| error.to_string())?;
    let answer: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| String::from_utf8_lossy(&output.stderr).trim().to_string())?;
    if answer["ok"] == true {
        Ok(answer["result"].clone())
    } else {
        Err(answer["message"]
            .as_str()
            .unwrap_or("The test gxserver refused the request.")
            .to_string())
    }
}

/// The window's picture for Submit to Community themes.
pub(super) fn window_picture() -> Result<Vec<u8>, String> {
    let path = std::env::var(WINDOW_PICTURE)
        .map_err(|_| "Ghostex couldn\u{2019}t take a picture of the window.".to_string())?;
    std::fs::read(path).map_err(|error| error.to_string())
}

/// Whether `/api/theme` `params` change the look (the page then reads the server's settings back).
pub(super) fn changes_look(params: &Value) -> bool {
    matches!(
        params["op"].as_str(),
        Some("set" | "apply" | "communityApply" | "undo" | "redo")
    )
}

/// The test gxserver's settings, when the preview talks to one.
pub(super) fn server_settings() -> Option<serde_json::Map<String, Value>> {
    let env_file = std::env::var(THEME_ENV).ok()?;
    let output = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(r#". "$1" && cat "$GHOSTEX_HOME/native-sidebar-settings.json""#)
        .arg("sh")
        .arg(&env_file)
        .output()
        .ok()?;
    match serde_json::from_slice::<Value>(&output.stdout).ok()? {
        Value::Object(settings) => Some(settings),
        _ => None,
    }
}

/// A settings save of the look on the test gxserver too, through `/api/theme` `set` (the app's own
/// save writes the file gxserver reads; writing that file here would stop gxserver saving at all),
/// so its answers follow the page. Settings `set` doesn't take (the kept look from before trying)
/// stay on the page only.
pub(super) fn save_on_server(patch: &serde_json::Map<String, Value>) {
    if std::env::var(THEME_ENV).is_err() {
        return;
    }
    let mut changes: serde_json::Map<String, Value> = patch
        .iter()
        .filter(|(key, value)| key.as_str() != "themeBeforeTrying" && !value.is_null())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    // `set` takes theme colours one role at a time (`dark.<role>`, "default" to clear one).
    if let Some(Value::Object(roles)) = changes.remove("themeRoles") {
        let current = server_settings()
            .and_then(|settings| settings.get("themeRoles").cloned())
            .unwrap_or(Value::Null);
        for appearance in ["dark", "light"] {
            let wanted = roles.get(appearance).and_then(Value::as_object);
            let mut names: Vec<String> = wanted
                .map(|wanted| wanted.keys().cloned().collect())
                .unwrap_or_default();
            if let Some(now) = current.get(appearance).and_then(Value::as_object) {
                names.extend(now.keys().cloned());
            }
            names.sort();
            names.dedup();
            for name in names {
                let value = wanted
                    .and_then(|wanted| wanted.get(&name))
                    .cloned()
                    .unwrap_or_else(|| json!("default"));
                changes.insert(format!("{appearance}.{name}"), value);
            }
        }
    }
    // A setting this computer's Settings doesn't show (a platform's own row) is refused by name;
    // it is left out and the rest saved.
    while !changes.is_empty() {
        let Err(error) = forward("/api/theme", &json!({ "op": "set", "changes": changes })) else {
            return;
        };
        let refused = changes
            .keys()
            .find(|key| error.contains(&format!("({key})")))
            .cloned();
        match refused {
            Some(key) => {
                changes.remove(&key);
            }
            None => {
                eprintln!("test gxserver refused the save: {error}");
                return;
            }
        }
    }
}
