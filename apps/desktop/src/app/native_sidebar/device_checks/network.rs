use super::*;
use crate::app::window::settings_modal::fields::steady::{unseen, waiting_bar};
use std::collections::BTreeSet;

/// CDXC:RemoteMachines 2026-12-13 DECISION:
/// Use one mesh in Remote. Select a computer to inspect or edit it and drag one computer onto another to review a connection. This replaces the separate From and To columns in Device checks.
pub(super) fn network(
    edges: &[(usize, String, &Value)],
    checks: &Checks,
    app: &GhostexGpuiApp,
    cx: &mut Context<GhostexGpuiApp>,
) -> AnyElement {
    let ink = titlebar_active_text_color();
    let quiet = ink.opacity(0.72);
    let selected = checks.expanded.as_deref();
    let mut nodes = Vec::<MeshNode>::new();
    let mut servers = BTreeMap::<String, usize>::new();
    let mut machines = BTreeMap::<String, usize>::new();
    let mut sources = BTreeMap::new();
    let mut identities = BTreeMap::new();

    // An outgoing machine id belongs to its reporter. Only the inventory on
    // this computer can map it to a sidebar machine or a pairing action.
    for (i, (label, report)) in checks.reports.iter().enumerate() {
        let local = report
            .as_ref()
            .ok()
            .filter(|v| v["schemaVersion"] == 1)
            .and_then(|v| rows(v).first())
            .filter(|r| r["kind"] == "local");
        let id = local
            .and_then(|r| r["id"].as_str())
            .filter(|id| !id.is_empty());
        let machine = if i == 0 {
            Some(ghostex_gx_core::LOCAL_MACHINE_ID.to_owned())
        } else {
            checks.sources.get(i).cloned().flatten()
        };
        let index = id
            .and_then(|id| servers.get(id).copied())
            .unwrap_or_else(|| {
                let index = nodes.len();
                nodes.push(MeshNode {
                    name: local.map(device_name).unwrap_or(label).to_owned(),
                    machine: machine.clone(),
                    selection: format!("local:{i}"),
                    status: if i == 0 {
                        "This computer"
                    } else if local.is_some() {
                        if report.as_ref().is_ok_and(|v| v["checked"] == true) {
                            "Checked"
                        } else {
                            "Saved"
                        }
                    } else if matches!(report, Err(reason) if reason == BUSY_ELSEWHERE) {
                        "Checking…"
                    } else {
                        "No report"
                    }
                    .into(),
                    color: quiet,
                    highlighted: false,
                    elsewhere: false,
                    gone: false,
                });
                if let Some(id) = id {
                    servers.insert(id.to_owned(), index);
                    identities.insert(index, id.to_owned());
                }
                index
            });
        if let Some(machine) = machine {
            machines.insert(machine, index);
        }
        sources.insert(i, index);
    }

    let mut lines = Vec::new();
    let mut lanes = BTreeMap::<(usize, usize), usize>::new();
    for (i, _, r) in edges {
        // Server-only channels and backup routes remain under Technical details.
        // Drawing them as return links would imply a saved machine.
        if !saved_machine(r) {
            continue;
        }
        let Some(&a) = sources.get(i) else { continue };
        let key = format!("{i}:{}", text(r, "id"));
        let machine = r["machineId"]
            .as_str()
            .filter(|s| *i == 0 && !s.is_empty() && *s != ghostex_gx_core::LOCAL_MACHINE_ID);
        let sid = r["serverId"].as_str().filter(|s| !s.is_empty());
        let local_index = machine.and_then(|id| machines.get(id).copied());
        // During a reconnect the source report and the local inventory can
        // disagree. Keep that result separate until their identities match.
        let matches = local_index.filter(|index| {
            sid.is_none_or(|id| identities.get(index).is_none_or(|known| known == id))
        });
        let known = sid.and_then(|id| servers.get(id).copied());
        let stale = checks.stale || checks.reports[*i].1.as_ref().is_ok_and(expired_report);
        let (status, color) = app.state_of(*i, r, stale);
        let b = known.or(matches).unwrap_or_else(|| {
            nodes.push(MeshNode {
                name: device_name(r).to_owned(),
                machine: None,
                selection: key.clone(),
                status: if *i == 0 {
                    status.to_owned()
                } else {
                    format!("From {}", nodes[a].name)
                },
                color: if *i == 0 { color } else { quiet },
                highlighted: false,
                elsewhere: *i != 0,
                gone: false,
            });
            nodes.len() - 1
        });
        if let Some(id) = sid {
            servers.entry(id.to_owned()).or_insert(b);
            identities.entry(b).or_insert_with(|| id.to_owned());
        }
        if let Some(id) = machine
            && b != 0
            && local_index.is_none_or(|index| index == b)
        {
            machines.insert(id.to_owned(), b);
            let node = &mut nodes[b];
            node.machine = Some(id.to_owned());
            node.name = device_name(r).to_owned();
            node.selection = key.clone();
            node.status = status.to_owned();
            node.color = color;
        }
        let strong = selected == Some(key.as_str())
            || checks.pair.as_ref().is_some_and(|(x, y)| {
                let p = nodes[a].machine.as_ref();
                let q = nodes[b].machine.as_ref();
                (p == Some(x) && q == Some(y)) || (p == Some(y) && q == Some(x))
            });
        if strong {
            nodes[b].highlighted = true;
        }
        if a == b {
            continue;
        }
        let pair = (a.min(b), a.max(b));
        let count = lanes.entry(pair).or_default();
        lines.push(MeshLine {
            a,
            b,
            key,
            color,
            strong,
            lane: *count,
            dashed: stale || (r["state"] != "live" && r["state"] != "failed"),
        });
        *count += 1;
    }
    if nodes.is_empty() {
        return div().into_any_element();
    }
    // Every tile keeps the place it was first drawn in, whatever order the answers come in.
    let stands = checks.map_stands.replace(true);
    let mut from_others = checks.from_others.borrow_mut();
    if !stands || checks.removed {
        from_others.clear();
    }
    let mut keys: Vec<String> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let named = |(key, _): &(String, String)| *key == node.name;
            let key = node.machine.as_ref().or_else(|| identities.get(&index));
            // It got its tile when only its name was known.
            let key = key.filter(|_| !(node.elsewhere && from_others.iter().any(named)));
            key.unwrap_or(&node.name).clone()
        })
        .collect();
    let gone = {
        let here = keys.iter().chain(identities.values());
        no_longer_named(&from_others, &here.map(String::as_str).collect())
    };
    for (key, name) in gone {
        nodes.push(MeshNode {
            name,
            machine: None,
            selection: String::new(),
            status: "No report".into(),
            color: quiet,
            highlighted: false,
            elsewhere: true,
            gone: true,
        });
        keys.push(key);
    }
    let mut order: Vec<(usize, usize)> = nodes
        .iter()
        .zip(&keys)
        .enumerate()
        .filter_map(|(index, (node, key))| {
            if node.elsewhere {
                if stands && held_back(checks, key) {
                    return None;
                }
                if !from_others.iter().any(|(one, _)| one == key) {
                    from_others.push((key.clone(), node.name.clone()));
                }
            }
            Some((place_in(&checks.tile_order, key), index))
        })
        .collect();
    drop(from_others);
    order.sort_unstable();
    let more = nodes.len() - order.len();
    let mut moved = vec![None; nodes.len()];
    let mut was: Vec<Option<MeshNode>> = nodes.into_iter().map(Some).collect();
    let mut nodes = Vec::with_capacity(was.len());
    for (index, (_, old)) in order.into_iter().enumerate() {
        moved[old] = Some(index);
        nodes.extend(was[old].take());
    }
    let lines: Vec<MeshLine> = lines
        .into_iter()
        .filter_map(|line| {
            let (a, b) = moved[line.a].zip(moved[line.b])?;
            Some(MeshLine { a, b, ..line })
        })
        .collect();
    let lanes: BTreeMap<(usize, usize), usize> = lanes
        .into_iter()
        .filter_map(|((a, b), count)| {
            let (a, b) = moved[a].zip(moved[b])?;
            Some(((a.min(b), a.max(b)), count))
        })
        .collect();
    let n = nodes.len();
    let available = computers(checks);
    let several = available.len() > 1;
    let can_drag = several && !checks.busy;
    let eligible = |machine: &String| available.iter().any(|pc| &pc.id == machine);
    let link = if n == 3 && !lanes.contains_key(&(1, 2)) {
        nodes[1]
            .machine
            .clone()
            .filter(eligible)
            .zip(nodes[2].machine.clone().filter(eligible))
    } else {
        None
    };
    let height = mesh_height(n);
    let mut graph = div().relative().w_full().flex_none().h(px(height));
    if !lines.is_empty() {
        graph = mesh_arrows(graph, n, lines, lanes, cx);
    }

    let mut names = BTreeMap::<String, usize>::new();
    for node in &nodes {
        *names.entry(node.name.clone()).or_default() += 1;
    }
    for (index, node) in nodes.into_iter().enumerate() {
        let active = node.highlighted
            || selected == Some(node.selection.as_str())
            || (index == 0 && checks.pair.is_none() && selected.is_none());
        let machine = node.machine;
        let key = node.selection;
        let label = if names[&node.name] > 1 {
            format!("{} · {}", node.name, index + 1)
        } else {
            node.name
        };
        let status = tile_status(&node.status, node.color).into_any_element();
        let mut tile = tile(
            app,
            index,
            n,
            active,
            machine.as_deref(),
            label.clone(),
            status,
        )
        .aria_label(format!("{label} · {}", node.status));
        let drag = machine.filter(|id| can_drag && eligible(id));
        // Nothing is known of it any more that a click could show.
        tile = if node.gone {
            tile.opacity(0.5)
        } else {
            tile.role(gpui::Role::Button)
                .focusable()
                .tab_stop(true)
                .focus_visible(move |s| s.border_color(ink))
                .hover(move |s| s.border_color(quiet))
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    select_mesh_result(app, key.clone(), false, cx);
                }))
        };
        if let Some(id) = drag {
            let target = id.clone();
            let generation = checks.generation;
            tile = tile
                .on_drag(
                    MeshDrag {
                        id: id.clone(),
                        label,
                        generation,
                    },
                    |drag, _, _, cx| cx.new(|_| drag.clone()),
                )
                .drag_over::<MeshDrag>(move |s, drag, _, _| {
                    if drag.id != target && drag.generation == generation {
                        let accent = channel_color(true);
                        s.border_2().border_color(accent).bg(accent.opacity(0.12))
                    } else {
                        s
                    }
                })
                .on_drop(cx.listener(move |app, drag: &MeshDrag, _, cx| {
                    cx.stop_propagation();
                    if drag.id != id && drag.generation == app.native_sidebar.checks.generation {
                        app.review_mesh_pair(drag.id.clone(), id.clone(), cx);
                    }
                }));
        }
        graph = graph.child(tile);
    }
    if let Some((a, b)) = link
        && can_drag
    {
        graph =
            graph.child(
                h_flex()
                    .id("mesh-join")
                    .role(gpui::Role::Button)
                    .aria_label("Connect the two remote computers")
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(move |s| s.border_color(ink))
                    .absolute()
                    .top(px(height - MESH_H / 2. - 18.))
                    .left(gpui::relative(0.5))
                    .ml(px(-18.))
                    .size(px(36.))
                    .justify_center()
                    .cursor_pointer()
                    .border_1()
                    .border_color(titlebar_popup_menu_border_color())
                    .rounded_full()
                    .bg(card_fill())
                    .hover(move |s| s.border_color(ink))
                    .child(titlebar_svg_icon("titlebar/plus.svg", 18., ink))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.review_mesh_pair(a.clone(), b.clone(), cx)
                    })),
            );
    }
    v_flex()
        .w_full()
        .flex_none()
        .gap(px(12.))
        .child(graph)
        // While a check runs the line stays, so the list under it does too.
        .when(several, |map| {
            let more = (more > 0).then(|| show_more(more, cx));
            map.child(
                h_flex()
                    .relative()
                    .w_full()
                    .child(drag_line())
                    .children(more),
            )
        })
        .into_any_element()
}

/// Whether a computer that only another one knows waits, because the map stands without it. It
/// comes with that one's answer, and one more tile would give every other a new place and push the
/// list. It is there after [`show_more`], and when the page opens the next time.
fn held_back(checks: &Checks, key: &str) -> bool {
    !checks.tile_order.borrow().iter().any(|one| one == key)
}

/// The computers of `from_others` that aren't `here` any more: the one that knew them doesn't name
/// them now, or doesn't answer. One tile fewer would give the others new places and pull the list up.
fn no_longer_named(
    from_others: &[(String, String)],
    here: &BTreeSet<&str>,
) -> Vec<(String, String)> {
    from_others
        .iter()
        .filter(|(key, _)| !here.contains(key.as_str()))
        .cloned()
        .collect()
}

/// Draws the map with the `count` computers that wait, at the right end of the line under it.
fn show_more(count: usize, cx: &mut Context<GhostexGpuiApp>) -> gpui::Stateful<gpui::Div> {
    let ink = titlebar_active_text_color();
    let count = count.to_string();
    let words = ghostex_i18n::tr_args("Show {count} more", &[("count", &count)]);
    h_flex()
        .id("mesh-show-more")
        .role(gpui::Role::Button)
        .aria_label(words.clone())
        .focusable()
        .tab_stop(true)
        .absolute()
        .right_0()
        .top_0()
        .px(px(4.))
        .gap(px(4.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |s| s.bg(ink.opacity(0.08)))
        .focus_visible(move |s| s.bg(ink.opacity(0.12)))
        .child(muted(words))
        .child(titlebar_svg_icon(
            "titlebar/chevron-down.svg",
            13.,
            ink.opacity(0.72),
        ))
        .on_click(cx.listener(|app, _, _, cx| {
            app.native_sidebar.checks.map_stands.set(false);
            cx.notify();
        }))
}

fn select_mesh_result(
    app: &mut GhostexGpuiApp,
    key: String,
    is_arrow: bool,
    cx: &mut Context<GhostexGpuiApp>,
) {
    let checks = &mut app.native_sidebar.checks;
    checks.expanded = Some(key);
    checks.pair = None;
    if is_arrow
        && let Some((index, row_id)) = checks.expanded.as_deref().and_then(|k| k.split_once(':'))
        && let Ok(i) = index.parse::<usize>()
        && let Some((_, Ok(data))) = checks.reports.get(i)
        && let Some(row) = rows(data)
            .iter()
            .find(|r| text(r, "id") == row_id && r["kind"] == "computer" && r["routeOnly"] != true)
        && let Some(sid) = row["serverId"].as_str()
        && let Some(from) = if i == 0 {
            Some(ghostex_gx_core::LOCAL_MACHINE_ID)
        } else {
            checks.sources.get(i).and_then(Option::as_deref)
        }
    {
        let pcs = computers(checks);
        let mut matches = pcs
            .iter()
            .filter(|pc| server_id(checks, &pc.id) == Some(sid));
        if let Some(to) = matches.next()
            && matches.next().is_none()
            && from != to.id
        {
            checks.pair = Some((from.into(), to.id.clone()))
        }
    }
    checks.screen_help = None;
    scroll_down(&checks.scroll);
    cx.notify();
}

struct MeshNode {
    name: String,
    machine: Option<String>,
    selection: String,
    status: String,
    color: gpui::Hsla,
    highlighted: bool,
    /// Known only from what another computer said.
    elsewhere: bool,
    /// That one no longer says it.
    gone: bool,
}

#[derive(Clone)]
struct MeshDrag {
    id: String,
    label: String,
    generation: u64,
}

impl gpui::Render for MeshDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_ghost(
            format!("Drop onto a computer to connect {}", self.label),
            None,
            None,
            1.,
        )
    }
}

struct MeshLine {
    a: usize,
    b: usize,
    key: String,
    color: gpui::Hsla,
    strong: bool,
    dashed: bool,
    lane: usize,
}

const MESH_H: f32 = 82.;
const MESH_STEP: f32 = 178.;
const MESH_W: f32 = 0.33;

fn mesh_height(n: usize) -> f32 {
    match n {
        1 | 2 => MESH_H,
        3 => 2. * MESH_H + 58.,
        _ => (n.div_ceil(2) - 1) as f32 * MESH_STEP + MESH_H,
    }
}

fn drag_line() -> gpui::Div {
    muted("Drag one onto another to connect.").px(px(21.))
}

/// The map while this computer's answer is still to come: the computers the app knows by itself, in the
/// places they keep. What is known of each, and the lines between them, come with the answer.
pub(super) fn waiting_map(checks: &Checks, app: &GhostexGpuiApp) -> AnyElement {
    checks.map_stands.set(true);
    let palette = SettingsPalette::resolve(&app.gpui_native_panel_palette());
    let known = app.known_computers();
    let n = known.len();
    let mut map = div().relative().w_full().flex_none().h(px(mesh_height(n)));
    for (index, one) in known.iter().enumerate() {
        place_in(&checks.tile_order, &one.id);
        let twice = known.iter().filter(|other| other.name == one.name).count() > 1;
        let label = if twice {
            format!("{} · {}", one.name, index + 1)
        } else {
            one.name.clone()
        };
        let quiet = titlebar_active_text_color().opacity(0.72);
        let status = if index == 0 {
            tile_status("This computer", quiet).into_any_element()
        } else {
            let bar = h_flex().absolute().inset_0().justify_center();
            div()
                .relative()
                .w_full()
                .child(unseen(tile_status("Connected", quiet)))
                .child(bar.child(waiting_bar(&palette, 58., 12.)))
                .into_any_element()
        };
        map = map.child(tile(
            app,
            index,
            n,
            index == 0,
            Some(&one.id),
            label,
            status,
        ));
    }
    v_flex()
        .w_full()
        .flex_none()
        .gap(px(12.))
        .child(map)
        .when(n > 1, |map| map.child(drag_line()))
        .into_any_element()
}

/// The tile of a computer at its place on the map of `n`.
fn tile(
    app: &GhostexGpuiApp,
    index: usize,
    n: usize,
    active: bool,
    machine: Option<&str>,
    label: String,
    status: AnyElement,
) -> gpui::Stateful<gpui::Div> {
    let ink = titlebar_active_text_color();
    let (left, top) = mesh_position(index, n);
    let icon = machine
        .and_then(|id| app.sidebar_machine_icon_asset(id))
        .or_else(|| {
            if index == 0 {
                crate::app::gx_chat::session_directory::this_computer_icon()
            } else {
                None
            }
        })
        .unwrap_or(crate::app::window::native_modal_kit::ComputerGlyph::PLAIN);
    v_flex()
        .id(("mesh-node", index))
        .absolute()
        .left(gpui::relative(left))
        .top(px(top))
        .w(gpui::relative(MESH_W))
        .h(px(MESH_H))
        .rounded(px(9.))
        .border_1()
        .border_color(if active {
            ink
        } else {
            titlebar_popup_menu_border_color()
        })
        .bg(card_fill())
        .justify_center()
        .items_center()
        .gap(px(4.))
        .px(px(5.))
        .child(super::super::computer_mark::computer_icon(
            icon,
            19.,
            1.,
            ink,
            index == 0 && crate::app::gx_chat::session_directory::mark_this_computer(),
            ink.opacity(0.72),
        ))
        .child(
            div()
                .w_full()
                .text_center()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(crate::app::screenshot_mode::masked_string(label)),
        )
        .child(status)
}

/// The line under the name on a tile.
fn tile_status(status: &str, color: gpui::Hsla) -> gpui::Div {
    div()
        .w_full()
        .text_center()
        .truncate()
        .text_size(px(12.))
        .text_color(color)
        .child(crate::app::screenshot_mode::masked_string(
            ghostex_i18n::tr(status).to_owned(),
        ))
}

fn mesh_position(index: usize, n: usize) -> (f32, f32) {
    if (n == 3 || n == 1) && index == 0 {
        return ((1. - MESH_W) / 2., 0.);
    }
    let slot = if n == 3 { index - 1 } else { index };
    (
        if slot.is_multiple_of(2) {
            0.
        } else {
            1. - MESH_W
        },
        if n == 3 {
            MESH_H + 58.
        } else {
            (slot / 2) as f32 * MESH_STEP
        },
    )
}

// Paint and hit-test the same curve using this frame's scrolled canvas
// bounds. Each arrow has its own lane, including both directions and backups.
fn mesh_arrows(
    graph: gpui::Div,
    count: usize,
    mut lines: Vec<MeshLine>,
    lanes: BTreeMap<(usize, usize), usize>,
    cx: &mut Context<GhostexGpuiApp>,
) -> gpui::Div {
    lines.sort_by_key(|l| l.strong);
    let focus = lines.iter().any(|l| l.strong);
    const MESH_SEGMENTS: usize = 20;
    let keys: Vec<_> = lines.iter().map(|l| l.key.clone()).collect();
    let hits = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let paint = hits.clone();
    let canvas = gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let mut segments = paint.borrow_mut();
            segments.clear();
            for line in &lines {
                let pair = (line.a.min(line.b), line.a.max(line.b));
                let total = lanes[&pair] as f32;
                let span = if count == 3 {
                    (w * 0.125).min(52.)
                } else {
                    52.
                };
                let offset = (line.lane as f32 - (total - 1.) / 2.) * (span / total).min(15.);
                let points = mesh_path(line.a, line.b, count, w, offset);
                let width = px(if line.strong { 3. } else { 1.8 });
                let color = if focus && !line.strong {
                    line.color.opacity(0.45)
                } else {
                    line.color
                };
                let mut path = gpui::PathBuilder::stroke(width);
                if line.dashed {
                    path = path.dash_array(&[px(6.), px(4.)]);
                }
                let [a, b, c, d] = points;
                let pos = |(x, y)| bounds.origin + gpui::point(px(x), px(y));
                path.move_to(pos(a));
                path.cubic_bezier_to(pos(d), pos(b), pos(c));
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
                let dx = d.0 - c.0;
                let dy = d.1 - c.1;
                let len = dx.hypot(dy).max(0.001);
                let tail = pos(d) - gpui::point(px(dx / len * 7.), px(dy / len * 7.));
                let wing = gpui::point(px(dy / len * 4.), px(-dx / len * 4.));
                let mut head = gpui::PathBuilder::stroke(width);
                head.move_to(tail + wing);
                head.line_to(pos(d));
                head.line_to(tail - wing);
                if let Ok(path) = head.build() {
                    window.paint_path(path, color);
                }
                let mut prev = pos(a);
                for step in 1..=MESH_SEGMENTS {
                    let t = step as f32 / MESH_SEGMENTS as f32;
                    let s = 1. - t;
                    let bezier = |a: f32, b: f32, c: f32, d: f32| {
                        s * s * s * a + 3. * s * s * t * b + 3. * s * t * t * c + t * t * t * d
                    };
                    let next = pos((bezier(a.0, b.0, c.0, d.0), bezier(a.1, b.1, c.1, d.1)));
                    segments.push((
                        f32::from(prev.x),
                        f32::from(prev.y),
                        f32::from(next.x - prev.x),
                        f32::from(next.y - prev.y),
                    ));
                    prev = next;
                }
            }
        },
    )
    .absolute()
    .size_full();
    graph.child(canvas).on_mouse_down(
        gpui::MouseButton::Left,
        cx.listener(move |app, event: &gpui::MouseDownEvent, _, cx| {
            let mut best = 8.;
            let mut nearest = None;
            for (k, chunk) in hits.borrow().chunks(MESH_SEGMENTS).enumerate() {
                for &(x, y, dx, dy) in chunk {
                    let u = f32::from(event.position.x) - x;
                    let v = f32::from(event.position.y) - y;
                    let t = ((u * dx + v * dy) / (dx * dx + dy * dy).max(0.001)).clamp(0., 1.);
                    let d = (u - dx * t).hypot(v - dy * t);
                    if d < best {
                        best = d;
                        nearest = Some(k);
                    }
                }
            }
            if let Some(k) = nearest {
                select_mesh_result(app, keys[k].clone(), true, cx);
            }
        }),
    )
}

fn mesh_path(a: usize, b: usize, n: usize, w: f32, offset: f32) -> [(f32, f32); 4] {
    if n == 3 && (a == 0 || b == 0) {
        let side = if a.max(b) == 1 { -1. } else { 1. };
        let x = w * (0.5 + 0.068 * side) + offset;
        let u = w * (0.5 + (0.5 - MESH_W / 2.) * side) + offset;
        let mut pts = [
            (x, MESH_H),
            (x, MESH_H + 32.),
            (u, MESH_H + 26.),
            (u, MESH_H + 58.),
        ];
        if b == 0 {
            pts.reverse();
        }
        return pts;
    }
    let port = |i| {
        let (left, top) = mesh_position(i, n);
        (
            if left == 0. { MESH_W * w } else { left * w },
            top + MESH_H / 2. + offset,
        )
    };
    if n >= 4 && a.abs_diff(b) == 2 {
        let (left, y) = mesh_position(a.min(b), n);
        let x = (left + MESH_W / 2.) * w + offset;
        let mut pts = [
            (x, y + MESH_H),
            (x, y + MESH_H + 25.),
            (x, y + MESH_STEP - 25.),
            (x, y + MESH_STEP),
        ];
        if a > b {
            pts.reverse()
        }
        return pts;
    }
    let (x, y) = port(a);
    let (u, v) = port(b);
    // Keep horizontal and diagonal routes on separate ports, including
    // the return lane. Otherwise one arrow can hide a different direction.
    let shift = if v > y {
        22.
    } else if v < y {
        -22.
    } else {
        0.
    };
    let (y, v) = (y + shift, v - shift);
    let bend = if x == u {
        let side = if x < w / 2. { 1. } else { -1. };
        side * (w * (0.075 + 0.035 * (a.abs_diff(b) / 2) as f32).min(0.20) + offset)
    } else {
        (u - x) * 0.45
    };
    [
        (x, y),
        (x + bend, y),
        (if x == u { u + bend } else { u - bend }, v),
        (u, v),
    ]
}

#[cfg(all(test, not(ghostex_web)))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_computer_that_nobody_names_any_more_keeps_a_tile_of_its_own() {
        let from_others = [
            ("S-desk".to_owned(), "Windows Desk".to_owned()),
            ("S-mini".to_owned(), "Mac mini".to_owned()),
        ];
        let here = BTreeSet::from(["local", "S-mini"]);
        assert_eq!(no_longer_named(&from_others, &here), from_others[..1]);
    }

    #[test]
    fn a_computer_forgotten_since_the_last_visit_is_not_drawn_from_memory() {
        let row = |id: &str| json!({ "id": id, "kind": "computer", "machineId": id });
        let mut checks = Checks {
            sources: vec![None, Some("pc".into()), Some("mini".into())],
            reports: vec![
                (
                    "This computer".into(),
                    Ok(json!({ "devices": [row("pc"), row("mini"), row("away")] })),
                ),
                ("PC".into(), Ok(json!({}))),
                ("Mac mini".into(), Ok(json!({}))),
            ],
            ..Default::default()
        };
        drop_forgotten(&mut checks, &[json!({ "id": "mini" })]);
        assert_eq!(checks.sources, [None, Some("mini".to_owned())]);
        assert_eq!(checks.reports.len(), 2);
        let own = checks.reports[0].1.as_ref().unwrap();
        assert_eq!(own["devices"], json!([row("mini")]));
    }
}
