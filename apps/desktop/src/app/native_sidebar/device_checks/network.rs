use super::*;
/// CDXC:RemoteMachines 2026-12-13 DECISION:
/// Use one mesh in Remote. Select a computer to inspect or edit it and drag one computer onto another to review a connection. This replaces the separate From and To columns in Device checks.
pub(super) fn network(
    edges: &[(usize, String, &Value)],
    checks: &Checks,
    app: &GhostexGpuiApp,
    cx: &mut Context<GhostexGpuiApp>,
) -> (AnyElement, Option<String>) {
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
                        "Report received"
                    } else {
                        "No report"
                    }
                    .into(),
                    color: quiet,
                    highlighted: false,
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
    let mut caption = None;
    for (i, source, r) in edges {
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
        let (status, color) = state_label(r, stale);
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
            // The card below names the computer and its state from here.
            caption = Some(if *i == 0 {
                format!("From {source} · {}", text(r, "route"))
            } else {
                format!("From {source} · {} · {status}", text(r, "route"))
            });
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
    let n = nodes.len();
    if n == 0 {
        return (div().into_any_element(), None);
    }
    let available = computers(checks);
    let can_drag = available.len() > 1 && !checks.busy;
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
    let height = match n {
        1 | 2 => MESH_H,
        3 => 2. * MESH_H + 58.,
        _ => (n.div_ceil(2) - 1) as f32 * MESH_STEP + MESH_H,
    };
    let mut graph = div().relative().w_full().flex_none().h(px(height));
    if !lines.is_empty() {
        graph = mesh_arrows(graph, n, lines, lanes, cx);
    }

    let mut names = BTreeMap::<String, usize>::new();
    for node in &nodes {
        *names.entry(node.name.clone()).or_default() += 1;
    }
    for (index, node) in nodes.into_iter().enumerate() {
        let (left, top) = mesh_position(index, n);
        let active = node.highlighted
            || selected == Some(node.selection.as_str())
            || (checks.pair.is_none()
                && selected.is_none()
                && node.machine.as_deref()
                    == available
                        .get(1)
                        .or_else(|| available.first())
                        .map(|pc| pc.id.as_str()));
        let machine = node.machine;
        let key = node.selection;
        let label = if names[&node.name] > 1 {
            format!("{} · {}", node.name, index + 1)
        } else {
            node.name
        };
        let icon = machine
            .as_deref()
            .and_then(|id| app.sidebar_machine_icon_asset(id))
            .or_else(|| {
                if index == 0 {
                    crate::app::gx_chat::session_directory::this_computer_icon()
                } else {
                    None
                }
            })
            .unwrap_or("titlebar/device-desktop.svg");
        let drag = machine.filter(|id| can_drag && eligible(id));
        let mut tile = v_flex()
            .id(("mesh-node", index))
            .role(gpui::Role::Button)
            .aria_label(format!("{label} · {}", node.status))
            .focusable()
            .tab_stop(true)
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
            .focus_visible(move |s| s.border_color(ink))
            .bg(card_fill())
            .hover(move |s| s.border_color(quiet))
            .justify_center()
            .items_center()
            .gap(px(4.))
            .px(px(5.))
            .cursor_pointer()
            .child(super::super::computer_mark::with_here_dot(
                titlebar_svg_icon(icon, 19., ink),
                19.,
                1.,
                index == 0 && crate::app::gx_chat::session_directory::mark_this_computer(),
                quiet,
            ))
            .child(
                div()
                    .w_full()
                    .text_center()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label.clone()),
            )
            .child(
                div()
                    .w_full()
                    .text_center()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(node.color)
                    .child(crate::app::screenshot_mode::masked_string(node.status)),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                select_mesh_result(app, key.clone(), false, cx);
            }));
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
                        s.border_color(ink).bg(card_fill())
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
    let mut pairs = h_flex().flex_wrap().gap(px(7.));
    let mut ids = 0;
    for (i, a) in available.iter().enumerate() {
        for b in available.iter().skip(i + 1) {
            let state = pair_state(checks, &a.id, &b.id);
            if checks.pair.is_some()
                || checks.all
                || matches!(state, PairState::Unknown | PairState::Missing)
                || (state == PairState::Both && available.len() > 4 && !checks.options)
            {
                continue;
            }
            let label = pair_label(checks, a, b);
            let aid = a.id.clone();
            let bid = b.id.clone();
            let selected = checks
                .pair
                .as_ref()
                .is_some_and(|(x, y)| (x == &aid && y == &bid) || (x == &bid && y == &aid));
            pairs = pairs.child(
                h_flex()
                    .id(("mesh-review", ids))
                    .role(gpui::Role::Button)
                    .aria_label(label.clone())
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(move |s| s.border_color(ink))
                    .bg(card_fill())
                    .px(px(10.))
                    .py(px(8.))
                    .gap(px(7.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(if selected {
                        ink
                    } else {
                        titlebar_popup_menu_border_color()
                    })
                    .cursor_pointer()
                    .hover(move |s| s.border_color(quiet))
                    .child(label)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.review_mesh_pair(aid.clone(), bid.clone(), cx)
                    })),
            );
            ids += 1usize;
        }
    }
    // The selected route is shown in the selected computer's card.
    let element = v_flex()
        .w_full()
        .flex_none()
        .gap(px(12.))
        .child(graph)
        .when(ids > 0, |v| v.child(pairs))
        .into_any_element();
    (element, caption.filter(|_| checks.pair.is_none()))
}

fn select_mesh_result(
    app: &mut GhostexGpuiApp,
    key: String,
    is_arrow: bool,
    cx: &mut Context<GhostexGpuiApp>,
) {
    let checks = &mut app.native_sidebar.checks;
    checks.expanded = Some(key);
    checks.handoff = false;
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
    checks.all = false;
    checks.connect_from = None;
    checks.screen_help = None;
    cx.notify();
}

struct MeshNode {
    name: String,
    machine: Option<String>,
    selection: String,
    status: String,
    color: gpui::Hsla,
    highlighted: bool,
}

#[derive(Clone)]
struct MeshDrag {
    id: String,
    label: String,
    generation: u64,
}

impl gpui::Render for MeshDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_ghost(self.label.clone(), None, None, 1.)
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
