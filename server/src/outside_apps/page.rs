//! The page an app sends the user's browser to. It shows six characters and waits. It has no button:
//! nothing on it can let an app in.

use serde_json::json;

use super::oauth::random_token;

/// Where the page asks how its sign-in stands, with its own secret in the body.
pub(crate) const STATUS_PATH: &str = "/oauth/status";

pub(crate) struct Page {
    pub(crate) html: String,
    pub(crate) headers: Vec<(&'static str, String)>,
}

const STYLE: &str = "\
:root{color-scheme:dark light;--bg:#0d0d0d;--card:#161616;--line:#2c2c2c;--box:#232323;--fg:#e0e2e6;--soft:#92969d}\
@media(prefers-color-scheme:light){:root{--bg:#f5f5f5;--card:#fff;--line:#dcdcdc;--box:#ececec;--fg:#262626;--soft:#626262}}\
*{box-sizing:border-box}body{margin:0;min-height:100vh;display:grid;place-items:center;padding:20px;background:var(--bg);color:var(--fg);font:16px/1.5 Inter,system-ui,sans-serif}\
main{width:100%;max-width:440px;padding:32px 24px;background:var(--card);border:1px solid var(--line);border-radius:14px;text-align:center}\
h1{margin:0 0 8px;font-size:20px;font-weight:600}p{margin:0;color:var(--soft)}\
.code{display:flex;justify-content:center;gap:6px;margin:26px 0;font:600 26px/1 ui-monospace,Menlo,Consolas,monospace}\
.code span{display:grid;place-items:center;width:44px;height:52px;background:var(--box);border:1px solid var(--line);border-radius:8px}\
.code span:nth-child(4){margin-left:12px}\
@media(max-width:400px){.code{gap:4px;font-size:22px}.code span{width:36px;height:46px}.code span:nth-child(4){margin-left:6px}}";

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn page(title: &str, body: &str, script: Option<&str>) -> Page {
    let nonce = random_token();
    let script = script.map_or(String::new(), |code| {
        format!("<script nonce=\"{nonce}\">{code}</script>")
    });
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\"><title>Ghostex</title><style nonce=\"{nonce}\">{STYLE}</style></head><body><main><h1 id=\"title\">{}</h1>{body}</main>{script}</body></html>",
        escaped(title)
    );
    let policy = format!(
        "default-src 'none'; style-src 'nonce-{nonce}'; script-src 'nonce-{nonce}'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    let headers = vec![
        ("content-type", "text/html; charset=utf-8".into()),
        ("content-security-policy", policy),
        ("x-frame-options", "DENY".into()),
        ("referrer-policy", "no-referrer".into()),
        ("cache-control", "no-store".into()),
        ("x-content-type-options", "nosniff".into()),
        ("cross-origin-resource-policy", "same-origin".into()),
    ];
    Page { html, headers }
}

/// A page that only says something. The text is Ghostex's own, never the app's.
pub(crate) fn message(title: &str, text: &str) -> Page {
    page(title, &format!("<p>{}</p>", escaped(text)), None)
}

/// Shown for every sign-in while no connect window is open, before the request is even read.
pub(crate) fn window_closed() -> Page {
    message(
        "Open Ghostex first",
        "In Ghostex, choose Use Ghostex in Another App and pick the app. Then start the sign-in in the app again.",
    )
}

/// The page with the characters to type. It has no Cross-Origin-Opener-Policy on purpose: an app
/// that opens it as a popup would lose its hold on it, take it for closed and give up. `code` and `secret` are made here, never sent by anybody.
pub(crate) fn waiting(code: &str, secret: &str) -> Page {
    let boxes: String = code
        .chars()
        .map(|c| format!("<span>{}</span>", escaped(&c.to_string())))
        .collect();
    let body = format!(
        "<p id=\"text\">Type this code in the Ghostex window that is waiting for it.</p><div class=\"code\" id=\"code\" aria-label=\"Code\">{boxes}</div><p id=\"note\">Didn't start this yourself? Close this page.</p>"
    );
    let ask = json!({ "secret": secret })
        .to_string()
        .replace('<', "\\u003c");
    let script = format!(
        "const ask={ask};\
const end=(title,text)=>{{document.getElementById('title').textContent=title;document.getElementById('text').textContent=text;document.getElementById('code').remove();document.getElementById('note').remove()}};\
let timer;const later=ms=>{{clearTimeout(timer);timer=setTimeout(look,ms)}};let busy=false,over=false;\
const look=async()=>{{if(busy||over)return;busy=true;let answer;try{{const reply=await fetch('{STATUS_PATH}',{{method:'POST',headers:{{'content-type':'application/json'}},body:JSON.stringify(ask),cache:'no-store',credentials:'omit',referrerPolicy:'no-referrer'}});if(!reply.ok)throw 0;answer=await reply.json()}}catch{{busy=false;later(3000);return}}\
busy=false;if(answer.state==='waiting'){{later(1500);return}}\
over=true;\
if(answer.state==='go'){{end('Back to the app','This page goes on by itself.');location.replace(answer.location);return}}\
end('This sign-in has ended','Start it again in the app. The Ghostex window must be open.')}};\
document.addEventListener('visibilitychange',()=>{{if(!document.hidden)look()}});later(1500);"
    );
    page("Connect to Ghostex", &body, Some(&script))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header<'a>(page: &'a Page, name: &str) -> &'a str {
        let found = page.headers.iter().find(|(known, _)| *known == name);
        found.map(|(_, value)| value.as_str()).unwrap_or_default()
    }

    #[test]
    fn the_page_cannot_be_framed_kept_or_passed_on() {
        let page = waiting("RTMKXW", "secret-1");
        assert!(header(&page, "content-security-policy").contains("frame-ancestors 'none'"));
        assert_eq!(header(&page, "referrer-policy"), "no-referrer");
        assert_eq!(header(&page, "cache-control"), "no-store");
        assert!(!page.html.contains("unsafe-inline") && !page.html.contains("<button"));
        let nonce = |page: &Page| header(page, "content-security-policy").to_string();
        assert_ne!(nonce(&page), nonce(&waiting("RTMKXW", "secret-1")));
    }

    #[test]
    fn a_page_shows_text_as_text() {
        let page = message("<b>", "\"><script>alert(1)</script>");
        assert!(!page.html.contains("<script") && page.html.contains("&lt;b&gt;"));
        let odd = waiting("RTMKXW", "</script><script>");
        assert_eq!(odd.html.matches("</script>").count(), 1);
    }
}
