//! What a page sends arrives once, whatever becomes of the app that shows it (theme.rs `handTo`).
//! The app's own half is in packages/gx-core/tests/page_answers_are_kept.rs.

use rquickjs::{Context, Promise, Runtime};
use serde_json::{json, Value};

use super::theme::PAGE_API;

const BROWSER: &str = include_str!("hand_over_tests.js");
/// What the desktop app puts into a page it shows.
const APP: &str =
    include_str!("../../../apps/desktop/src/app/window/visual_page_modal/page_submit.js");

/// Sends the page's answers. `app` is the app that shows it, if one does.
fn send(app: Option<App>, how: Value) -> Value {
    let page = PAGE_API
        .trim()
        .trim_start_matches("<script>")
        .trim_end_matches("</script>");
    let runtime = Runtime::new().unwrap();
    let context = Context::full(&runtime).unwrap();
    let outcome: String = context.with(|ctx| {
        ctx.eval::<(), _>(BROWSER).unwrap();
        if let Some(app) = app {
            let (script, word) = match app {
                App::Says(took) => (APP.to_string(), took.to_string()),
                App::Silent => (APP.to_string(), "null".to_string()),
                App::Old => {
                    let old = APP.replace("take.confirms = true;", "");
                    assert_ne!(old, APP);
                    (old, "null".to_string())
                }
            };
            ctx.eval::<(), _>(format!("appShowsPage({word})")).unwrap();
            ctx.eval::<(), _>(script).unwrap();
        }
        ctx.eval::<(), _>(page).unwrap();
        ctx.eval::<Promise, _>(format!("run({how})"))
            .unwrap()
            .finish()
            .unwrap()
    });
    serde_json::from_str(&outcome).expect(&outcome)
}

enum App {
    /// Whether it has the answers.
    Says(bool),
    Silent,
    /// From before 2026-12-30: it never says.
    Old,
}

fn by(app: usize, page: usize, resolved: Value) -> Value {
    let answers = json!({ "logo": "B" });
    json!({
        "app": vec![answers.clone(); app],
        "page": vec![answers; page],
        "resolved": resolved,
    })
}

#[test]
fn answers_the_app_has_are_left_to_it() {
    assert_eq!(
        send(Some(App::Says(true)), json!({})),
        by(1, 0, json!("app"))
    );
    // The window closes on the press.
    let closes = json!({ "leavesAfter": 50 });
    assert_eq!(send(Some(App::Says(true)), closes), by(1, 0, json!("app")));
}

#[test]
fn answers_the_app_does_not_have_are_sent_by_the_page() {
    for app in [App::Says(false), App::Silent] {
        assert_eq!(send(Some(app), json!({})), by(1, 1, json!("page")));
    }
    // The page goes away before the app said a word.
    let leaves = json!({ "leavesAfter": 50 });
    assert_eq!(send(Some(App::Silent), leaves), by(1, 1, Value::Null));
    // An older app drops what comes from a newer version of the page its window was opened on.
    let moved = json!({ "hash": "#gx-moved=1" });
    assert_eq!(send(Some(App::Old), moved.clone()), by(0, 1, json!("page")));
    assert_eq!(send(Some(App::Says(true)), moved), by(1, 0, json!("app")));
}

#[test]
fn a_page_alone_goes_on_trying_until_ghostex_is_back() {
    for away in [0, 5_000, 45_000] {
        assert_eq!(
            send(None, json!({ "awayFor": away })),
            by(0, 1, json!("page")),
            "away for {away} ms"
        );
    }
}
