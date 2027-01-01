//! Demo host for the native New Space / Edit Space dialog.
//! States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`): `edit` (Edit Space with a name,
//! the Launch icon, the Blue swatch and the Delete action); `first-project` (New Space
//! following its first project's icon); `pages` (Edit Space in Ghostex Flow with nothing limited),
//! `pages-limited` (with a choice on every page), `pages-many` (with long lists), `pages-loading`
//! and `pages-home` (Home's, without General); anything else opens the empty New Space dialog.
use super::space_editor_modal::space_editor_holds::*;
use super::space_editor_modal::*;
use gpui::{App, AppContext as _, Entity};
use std::cell::RefCell;
use std::rc::Rc;

fn account(kind: AccountKind, name: &str, email: &str, on: bool) -> ShownAccount {
    let codex = kind == AccountKind::Codex;
    ShownAccount {
        id: format!("{kind:?}-{email}"),
        kind,
        icon: Some(match codex {
            true => ("agent-icons/codex.svg", gpui::rgb(0xa0a0a0)),
            false => ("agent-icons/claude.svg", gpui::rgb(0xd97757)),
        }),
        name: name.to_string(),
        email: Some(email.to_string()),
        on,
        here: true,
        paused: false,
        manual: false,
    }
}

fn shown(state: &str) -> Option<SpaceHoldsShown> {
    use AccountKind::{Claude, Codex};
    let state = state.strip_prefix("pages")?;
    if state == "-loading" {
        return Some(SpaceHoldsShown {
            connectors: Some(ShownConnectors::default()),
            ..Default::default()
        });
    }
    let (limited, many) = (state != "" && state != "-home", state == "-many");
    let mut accounts = vec![
        account(Claude, "Harbour", "mara@harbour-shop.example", limited),
        account(Claude, "Personal", "mara.lindqvist@mail.example", false),
        account(Claude, "Side project", "hello@tinyboats.example", false),
    ];
    if many {
        accounts.extend((1..=9).map(|index| {
            let email = format!("team{index}@studio-nord.example");
            account(Claude, &format!("Studio {index}"), &email, index == 2)
        }));
        accounts[2].manual = true;
        accounts[3].here = false;
    }
    accounts.extend([
        account(Codex, "Harbour", "mara@harbour-shop.example", many),
        account(Codex, "Personal", "mara.lindqvist@mail.example", false),
        account(Codex, "Old trial", "trial@mail.example", false),
    ]);
    accounts.last_mut().unwrap().paused = true;
    let mut apps = vec![
        ("discord", "Discord"),
        ("github", "GitHub"),
        ("gmail", "Gmail"),
        ("googlecalendar", "Google Calendar"),
        ("googledrive", "Google Drive"),
    ];
    if many {
        apps.extend([
            ("slack", "Slack"),
            ("linear", "Linear"),
            ("notion", "Notion"),
            ("figma", "Figma"),
            ("stripe", "Stripe"),
        ]);
    }
    let apps = apps.into_iter().map(|(id, name)| ShownApp {
        id: id.to_string(),
        name: name.to_string(),
        label: String::new(),
        logo: format!("chat-tool-apps/{id}.svg").into(),
        on: match (limited, many) {
            (false, _) => true,
            (true, false) => matches!(id, "github" | "googledrive"),
            (true, true) => id != "gmail",
        },
    });
    let sign_ins = |pick, name: &str, on| ShownSignIns {
        pick,
        name: name.to_string(),
        on,
    };
    Some(SpaceHoldsShown {
        accounts: HeldList::Read(accounts),
        connectors: Some(ShownConnectors {
            apps: HeldList::Read(apps.collect()),
            only: limited,
        }),
        browser: vec![
            sign_ins(SignInsPick::Shared, "", !limited),
            sign_ins(SignInsPick::Own, "", limited),
            sign_ins(SignInsPick::Profile("2".to_string()), "Client tests", false),
        ],
    })
}

/// What the app does with a pick, on the made-up rows.
fn take(shown: &mut SpaceHoldsShown, pick: SpaceHoldsPick) {
    let apps = shown.connectors.as_mut();
    match (pick, apps, &mut shown.accounts) {
        (SpaceHoldsPick::Accounts { ids, on }, _, HeldList::Read(accounts)) => {
            let picked = accounts.iter_mut().filter(|row| ids.contains(&row.id));
            picked.for_each(|row| row.on = on);
        }
        (SpaceHoldsPick::SignIns(pick), _, _) => {
            shown
                .browser
                .iter_mut()
                .for_each(|row| row.on = row.pick == pick);
        }
        (pick, Some(connectors), _) => {
            let HeldList::Read(apps) = &mut connectors.apps else {
                return;
            };
            connectors.only = !matches!(pick, SpaceHoldsPick::EveryApp);
            apps.iter_mut().for_each(|app| match &pick {
                SpaceHoldsPick::App { id, on } if *id == app.id => app.on = *on,
                SpaceHoldsPick::OnlyApps(ids) => app.on = ids.contains(&app.id),
                SpaceHoldsPick::EveryApp => app.on = true,
                _ => {}
            });
        }
        _ => {}
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let holds = shown(&demo.state);
    let edit = demo.state == "edit" || holds.is_some();
    let paged = holds.is_some();
    let config = SpaceEditorModalConfig {
        mode: match (demo.state.as_str(), edit) {
            ("pages-home", _) => SpaceEditorMode::Home,
            (_, true) => SpaceEditorMode::Edit,
            _ => SpaceEditorMode::Create,
        },
        initial_name: edit.then(|| "Client work".to_string()),
        initial_icon: edit.then(|| "rocket".to_string()),
        initial_color: edit.then(|| "#3f8fc7".to_string()),
        initial_logo: None,
        initial_icon_source: (demo.state == "first-project").then(|| "firstProject".to_string()),
        holds: holds.clone(),
        palette: demo.palette,
    };
    type Dialog = Entity<GpuiSpaceEditorModalWindow>;
    let dialog: Rc<RefCell<Option<Dialog>>> = Rc::default();
    let held = Rc::new(RefCell::new(holds.unwrap_or_default()));
    let open = dialog.clone();
    let host: SpaceEditorModalHost = Rc::new(move |command, cx: &mut App| {
        match command {
            SpaceEditorModalCommand::Holds(pick) => {
                eprintln!("pick {pick:?}");
                take(&mut held.borrow_mut(), pick);
                let (open, held) = (open.clone(), held.clone());
                cx.defer(move |cx| {
                    if let Some(dialog) = open.borrow().as_ref() {
                        let shown = held.borrow().clone();
                        dialog.update(cx, |dialog, cx| dialog.show_holds(shown, cx));
                    }
                });
                return;
            }
            SpaceEditorModalCommand::Submit {
                name,
                icon,
                color,
                logo,
                icon_source,
            } => {
                let logo = logo.map_or(0, |logo| logo.len());
                eprintln!(
                    "submit name={name:?} icon={icon} color={color} logo={logo} chars source={icon_source:?}"
                );
            }
            SpaceEditorModalCommand::Delete => eprintln!("delete"),
            SpaceEditorModalCommand::Cancel => eprintln!("cancel"),
        }
        cx.quit();
    });
    let (width, height) = match paged {
        true => (SPACE_EDITOR_PAGES_WIDTH, SPACE_EDITOR_PAGES_HEIGHT),
        false => (SPACE_EDITOR_MODAL_WIDTH, SPACE_EDITOR_MODAL_INITIAL_HEIGHT),
    };
    let (_, view) = super::open_modal_window(
        width,
        height,
        move |window, cx| cx.new(|cx| GpuiSpaceEditorModalWindow::new(config, host, window, cx)),
        cx,
    );
    *dialog.borrow_mut() = Some(view);
}
