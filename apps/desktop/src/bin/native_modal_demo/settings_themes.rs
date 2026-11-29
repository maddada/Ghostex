//! The Themes page's community themes in the preview binary: with
//! `GHOSTEX_NATIVE_MODAL_DEMO_THEME_ENV` set to a test server's env.sh, `/api/theme` goes to that
//! test gxserver (its community catalog, Apply, Undo and Submit), and
//! `GHOSTEX_NATIVE_MODAL_DEMO_WINDOW_PICTURE` names the PNG Submit uses as the window's picture.
use serde_json::{Value, json};

const THEME_ENV: &str = "GHOSTEX_NATIVE_MODAL_DEMO_THEME_ENV";
const WINDOW_PICTURE: &str = "GHOSTEX_NATIVE_MODAL_DEMO_WINDOW_PICTURE";

pub(super) fn forwards(path: &str) -> bool {
    path == "/api/theme" && std::env::var(THEME_ENV).is_ok()
}

/// `path` on the test gxserver; blocks, so call it off the main thread.
pub(super) fn forward(path: &str, params: &Value) -> Result<Value, String> {
    let env_file = std::env::var(THEME_ENV).map_err(|_| format!("Set {THEME_ENV}."))?;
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
