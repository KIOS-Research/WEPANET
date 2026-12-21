//! The Map Viewer panel (left unless the user moves it), as in EPANET-UI's
//! `mapviewerframe.lfm`: View (Map / Report), Themes, Time and Layers.

use egui::{Color32, RichText, Sense, Ui, vec2};

use crate::app::{EpanetApp, Tool, ViewMode};
use crate::style::{LinkTheme, NodeTheme};

/// Elapsed time as EPANET-UI shows it, e.g. `06:00 hrs`.
fn format_hours(secs: u32) -> String {
    format!("{:02}:{:02} hrs", secs / 3600, (secs % 3600) / 60)
}

/// A titled group box.
pub(crate) fn group_box(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(crate::i18n::tr(title)).font(crate::fonts::bold(12.5)));
            ui.add_space(2.0);
            add(ui);
        });
    ui.add_space(6.0);
}

/// The panel's contents (see [`crate::dock`]).
pub(crate) fn pane(app: &mut EpanetApp, ui: &mut Ui) {
    let pal = app.palette();
    tool_hint(app, ui);
    crate::reports::selector(app, ui);
    crate::group::panel(app, ui);
    // The Overview Map takes the room the panel's contents leave (their
    // height is measured each frame), so that no scroll bar is needed.
    let content_id = egui::Id::new("map_viewer_content_height");
    let content_h: f32 = ui.ctx().data(|d| d.get_temp(content_id)).unwrap_or(520.0);
    if app.prefs.show_overview {
        let h = (ui.available_height() - content_h - 4.0).max(120.0);
        egui::Panel::bottom("overview_map")
            .exact_size(h)
            .frame(egui::Frame::NONE.fill(pal.form).inner_margin(6))
            .show(ui, |ui| overview(app, ui));
    }
    egui::ScrollArea::vertical()
        .id_salt("map_viewer")
        .auto_shrink(false)
        .show(ui, |ui| {
            let h = egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| contents(app, ui))
                .response
                .rect
                .height();
            ui.ctx().data_mut(|d| d.insert_temp(content_id, h));
        });
}

/// A theme drop-down. The list opens below the button and takes the height
/// left there, scrolling when the themes need more, so it never has to be
/// moved to fit the window; all its rows are the same widget, so it keeps a
/// steady size. Result themes are disabled until there are results.
fn theme_combo<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    value: &mut T,
    current: String,
    items: &[(T, String, bool)],
    split: usize,
) -> f32 {
    // the window's bottom less the button and the list's frame
    let below =
        ui.ctx().content_rect().bottom() - ui.cursor().top() - ui.spacing().interact_size.y - 24.0;
    egui::ComboBox::from_id_salt(id)
        .selected_text(crate::i18n::tr(&current))
        .width(130.0)
        .height(below.max(80.0))
        .show_ui(ui, |ui| {
            ui.set_min_width(150.0);
            for (k, (t, label, enabled)) in items.iter().enumerate() {
                // the EPANET-MSX species follow the other themes
                if k == split {
                    ui.separator();
                    ui.label(
                        egui::RichText::new(crate::i18n::tr("EPANET-MSX species"))
                            .weak()
                            .small(),
                    );
                }
                let t = *t;
                let resp = ui
                    .add_enabled(
                        *enabled,
                        egui::Button::selectable(*value == t, crate::i18n::tr(label)),
                    )
                    .on_disabled_hover_text(crate::i18n::tr("Run an analysis first"));
                if resp.clicked() {
                    *value = t;
                }
            }
        })
        .response
        .rect
        .right()
}

fn contents(app: &mut EpanetApp, ui: &mut Ui) {
    group_box(ui, "View", |ui| {
        ui.horizontal(|ui| {
            crate::widgets::radio_value(ui, &mut app.view_mode, ViewMode::Map, "Map");
            ui.add_space(16.0);
            crate::widgets::radio_value(ui, &mut app.view_mode, ViewMode::Report, "Report");
        });
    });

    group_box(ui, "Themes", |ui| {
        ui.label(crate::i18n::tr("Nodes"));
        // the pencil below the right end of the drop-down, as in EPANET-UI
        let combo_right = ui
            .horizontal(|ui| {
                let has_results = app.results.is_some();
                let items: Vec<(NodeTheme, String, bool)> = app
                    .node_themes()
                    .into_iter()
                    .map(|t| (t, app.node_theme_name(t), !t.is_result() || has_results))
                    .collect();
                let current = app.node_theme_name(app.prefs.node_theme);
                let right = theme_combo(
                    ui,
                    "node_theme",
                    &mut app.prefs.node_theme,
                    current,
                    &items,
                    items
                        .iter()
                        .filter(|i| !matches!(i.0, NodeTheme::Msx(_)))
                        .count(),
                );
                ui.label(RichText::new(app.node_theme_units(app.prefs.node_theme)).weak());
                right
            })
            .inner;
        ui.horizontal(|ui| {
            crate::widgets::checkbox(ui, &mut app.prefs.node_legend_visible, "Legend");
            ui.add_space((combo_right - PENCIL - ui.cursor().left()).max(4.0));
            if ui
                .add(pencil_button())
                .on_hover_text(crate::i18n::tr("Edit the node legend"))
                .clicked()
            {
                if app.prefs.node_style.active() {
                    crate::styling::open(app, crate::styling::Layer::Nodes);
                } else {
                    crate::dialogs::open_legend_editor(app, true);
                }
            }
        });
        ui.add_space(4.0);
        ui.label(crate::i18n::tr("Links"));
        let combo_right = ui
            .horizontal(|ui| {
                let has_results = app.results.is_some();
                let items: Vec<(LinkTheme, String, bool)> = app
                    .link_themes()
                    .into_iter()
                    .map(|t| (t, app.link_theme_name(t), !t.is_result() || has_results))
                    .collect();
                let current = app.link_theme_name(app.prefs.link_theme);
                let right = theme_combo(
                    ui,
                    "link_theme",
                    &mut app.prefs.link_theme,
                    current,
                    &items,
                    items
                        .iter()
                        .filter(|i| !matches!(i.0, LinkTheme::Msx(_)))
                        .count(),
                );
                ui.label(RichText::new(app.link_theme_units(app.prefs.link_theme)).weak());
                right
            })
            .inner;
        ui.horizontal(|ui| {
            crate::widgets::checkbox(ui, &mut app.prefs.link_legend_visible, "Legend");
            ui.add_space((combo_right - PENCIL - ui.cursor().left()).max(4.0));
            if ui
                .add(pencil_button())
                .on_hover_text(crate::i18n::tr("Edit the link legend"))
                .clicked()
            {
                if app.prefs.link_style.active() {
                    crate::styling::open(app, crate::styling::Layer::Links);
                } else {
                    crate::dialogs::open_legend_editor(app, false);
                }
            }
        });
    });

    // Like EPANET-UI, the Time group only appears once there are results.
    if let Some(res) = &app.results {
        let start = eui_core::analysis::start_clocktime(&app.net);
        group_box(ui, "Time", |ui| {
            let n = res.n_periods;
            let t = res.period_time(app.period);
            let label = if res.duration == 0 || n <= 1 {
                crate::i18n::tr("Single period").to_string()
            } else {
                format!(
                    "{}  ({})",
                    format_hours(t),
                    eui_core::analysis::clock_time(start + t)
                )
            };
            ui.label(label);
            if n > 1 {
                let p = app.period;
                ui.spacing_mut().slider_width = ui.available_width() - 10.0;
                let mut v = p as f64;
                let r = crate::widgets::slider(
                    ui,
                    true,
                    &mut v,
                    0.0..=(n - 1) as f64,
                    false,
                    Some(1.0),
                );
                // the arrow keys step through the periods also while no
                // other control has the keyboard
                if !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                    use crate::widgets::SliderMove;
                    v = match crate::widgets::slider_keys(ui) {
                        SliderMove::None => v,
                        SliderMove::Start => 0.0,
                        SliderMove::End => (n - 1) as f64,
                        SliderMove::Steps(k) => (v + k as f64).clamp(0.0, (n - 1) as f64),
                    };
                }
                app.period = v.round() as usize;
            }
            ui.add_space(4.0);
            ui.spacing_mut().slider_width = (ui.available_width() - 110.0).max(40.0);
            ui.horizontal(|ui| {
                let label = crate::i18n::tr(if app.animating { "Stop" } else { "Animate" });
                if ui
                    .add_enabled(n > 1, egui::Button::new(label).min_size(vec2(84.0, 28.0)))
                    .clicked()
                {
                    app.animating = !app.animating;
                }
                let mut fps = app.prefs.animate_fps as f64;
                let r = crate::widgets::slider(ui, n > 1, &mut fps, 0.5..=20.0, true, None);
                app.prefs.animate_fps = fps as f32;
                r.on_hover_text(crate::i18n::tr("Animation speed"));
            });
        });
    }

    group_box(ui, "Layers", |ui| {
        crate::widgets::checkbox(ui, &mut app.prefs.show_junctions, "Junctions");
        crate::widgets::checkbox(ui, &mut app.prefs.show_tanks, "Tanks/Reservoirs");
        crate::widgets::checkbox(ui, &mut app.prefs.show_links, "Links");
        crate::widgets::checkbox(ui, &mut app.prefs.show_pumps, "Pumps");
        crate::widgets::checkbox(ui, &mut app.prefs.show_valves, "Valves");
        crate::widgets::checkbox(ui, &mut app.prefs.show_map_labels, "Map Labels");
        ui.add_enabled(
            app.prefs.basemap != crate::basemap::BasemapKind::None,
            crate::widgets::Checkbox::new(&mut app.prefs.show_basemap, "Basemap"),
        )
        .on_disabled_hover_text(crate::i18n::tr(
            "Add a basemap from the Map toolbar (Basemap > Load)",
        ));
        crate::widgets::checkbox(ui, &mut app.prefs.show_overview, "Overview Map");
    });
}

const PENCIL: f32 = 28.0;

/// The small pencil button beside "Legend".
fn pencil_button() -> impl egui::Widget {
    |ui: &mut Ui| {
        let (rect, resp) = ui.allocate_exact_size(vec2(PENCIL, PENCIL), Sense::click());
        let v = ui.visuals();
        ui.painter().rect(
            rect,
            2.0,
            if resp.hovered() {
                v.widgets.hovered.weak_bg_fill
            } else {
                v.extreme_bg_color
            },
            v.widgets.inactive.bg_stroke,
            egui::StrokeKind::Inside,
        );
        crate::icons::paint(
            ui.painter(),
            crate::icons::Icon::Pencil,
            rect.center(),
            17.0,
            v.text_color(),
        );
        resp
    }
}

/// Instructions shown while adding objects, as in EPANET-UI's hint panel.
fn tool_hint(app: &mut EpanetApp, ui: &mut Ui) {
    let (title, steps): (&str, &[&str]) = match app.tool {
        Tool::AddNode(_) => (
            "To Add a Node:",
            &[
                "Move the pointer to the location of the new node and left-click.",
                "Repeat to add more nodes.",
                "Press Escape or right-click to quit adding nodes.",
            ],
        ),
        Tool::AddLink(_) => (
            "To Add a Link:",
            &[
                "Left-click on the start node of the link, move the pointer to the end node and left-click again.",
                "Left-click at intermediate points to shape the link, or on a pipe to split it there. Press Enter or right-click to end the link at the last point, Escape to cancel it.",
                "Repeat to add more links.",
                "Press Escape or right-click to quit adding links.",
            ],
        ),
        Tool::AddLabel => (
            "To Add a Label:",
            &[
                "Left-click at the label's location.",
                "Type in the label's text and press Enter.",
                "Repeat to add more labels.",
                "Press Escape or right-click to quit adding labels.",
            ],
        ),
        Tool::Region => (
            "To Select a Region:",
            &[
                "Left-click at the corners of a polygon, then right-click or press Enter to close it; or drag a rectangle.",
                "Hold Shift to add to the objects already selected; press Enter alone to select the whole network.",
                "Press Delete to delete the objects selected, Escape to quit.",
            ],
        ),
        _ => return,
    };
    let bg = if ui.visuals().dark_mode {
        Color32::from_rgb(0x3a, 0x38, 0x2a)
    } else {
        crate::style::HINT_BG
    };
    egui::Frame::NONE
        .fill(bg)
        .inner_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 10,
            bottom: 16,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(crate::i18n::tr(title)).font(crate::fonts::bold(13.0)));
            for s in steps {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.add(egui::Label::new(crate::i18n::tr(s)).wrap());
                });
            }
            if app.tool == Tool::Region {
                ui.add_space(12.0);
                crate::multi::tag_ui(app, ui);
            }
        });
}

/// Shows the Map Query panel, empty, for the theme the map shows.
pub(crate) fn open_query(app: &mut EpanetApp) {
    let q = &mut app.query;
    q.open = true;
    q.value.clear();
    q.active = false;
    q.hits.clear();
    q.node_theme = None;
    q.link_theme = None;
    app.prefs.docks.activate(crate::dock::Pane::Query);
}

pub(crate) fn close_query(app: &mut EpanetApp) {
    app.query.open = false;
    app.query.active = false;
    app.query.hits.clear();
}

/// The Map Query panel, as EPANET-UI's `mapquery` frame: Find
/// (Nodes or Links) with a theme, below / equal to / above a value. Search
/// (or Enter) highlights the items that match and shows their theme on the map.
pub(crate) fn query_pane(app: &mut EpanetApp, ui: &mut Ui) {
    use crate::i18n::{tr, trf};
    let pal = app.palette();
    // every theme but None, with the EPANET-MSX species
    let node_themes: Vec<(NodeTheme, String)> = app
        .node_themes()
        .into_iter()
        .skip(1)
        .map(|t| (t, app.node_theme_name(t)))
        .collect();
    let link_themes: Vec<(LinkTheme, String)> = app
        .link_themes()
        .into_iter()
        .skip(1)
        .map(|t| (t, app.link_theme_name(t)))
        .collect();
    fn name_of<T: PartialEq>(all: &[(T, String)], t: T) -> String {
        all.iter()
            .find(|(k, _)| *k == t)
            .map_or_else(String::new, |(_, n)| n.clone())
    }
    let mut run = false;
    // EPANET-UI's frame is 239 wide: labels at 16, fields from 64 to 193;
    // here the same proportions of the panel's width
    let k = ui.available_width() / 239.0;
    egui::Frame::NONE
        .fill(pal.form)
        .inner_margin(egui::Margin {
            left: (16.0 * k) as i8,
            right: 0,
            top: 10,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // the theme shown on the map, until another is chosen
            let (map_node, map_link) = (app.prefs.node_theme, app.prefs.link_theme);
            let q = &mut app.query;
            let node_theme =
                *q.node_theme
                    .get_or_insert(if node_themes.iter().any(|(t, _)| *t == map_node) {
                        map_node
                    } else {
                        NodeTheme::Pressure
                    });
            let link_theme =
                *q.link_theme
                    .get_or_insert(if link_themes.iter().any(|(t, _)| *t == map_link) {
                        map_link
                    } else {
                        LinkTheme::Flow
                    });
            let (label_w, field_w, half_w) = (48.0 * k, 129.0 * k, 80.0 * k);
            let label = |ui: &mut Ui, text: &str| {
                ui.allocate_ui_with_layout(
                    vec2(label_w, ui.spacing().interact_size.y),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(label_w);
                        ui.label(tr(text))
                    },
                );
            };
            ui.spacing_mut().item_spacing = vec2(0.0, 16.0);
            ui.horizontal(|ui| {
                label(ui, "Find");
                egui::ComboBox::from_id_salt("q_find")
                    .selected_text(tr(if q.nodes { "Nodes" } else { "Links" }))
                    .width(field_w)
                    .show_ui(ui, |ui| {
                        for (nodes, text) in [(true, "Nodes"), (false, "Links")] {
                            if ui.selectable_value(&mut q.nodes, nodes, tr(text)).changed() {
                                q.active = false;
                            }
                        }
                    });
            });
            ui.horizontal(|ui| {
                label(ui, "with");
                if q.nodes {
                    egui::ComboBox::from_id_salt("q_node")
                        .selected_text(tr(&name_of(&node_themes, node_theme)))
                        .width(field_w)
                        .show_ui(ui, |ui| {
                            for (th, name) in node_themes.iter().cloned() {
                                if ui.selectable_label(node_theme == th, tr(&name)).clicked() {
                                    q.node_theme = Some(th);
                                    q.active = false;
                                }
                            }
                        });
                } else {
                    egui::ComboBox::from_id_salt("q_link")
                        .selected_text(tr(&name_of(&link_themes, link_theme)))
                        .width(field_w)
                        .show_ui(ui, |ui| {
                            for (th, name) in link_themes.iter().cloned() {
                                if ui.selectable_label(link_theme == th, tr(&name)).clicked() {
                                    q.link_theme = Some(th);
                                    q.active = false;
                                }
                            }
                        });
                }
            });
            let ops = ["below", "equal to", "above"];
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("q_op")
                    .selected_text(tr(ops[q.op]))
                    .width(half_w)
                    .show_ui(ui, |ui| {
                        for (n, s) in ops.iter().enumerate() {
                            if ui.selectable_value(&mut q.op, n, tr(s)).changed() {
                                q.active = false;
                            }
                        }
                    });
                ui.add_space(label_w + field_w - 2.0 * half_w);
                let r = ui.add(egui::TextEdit::singleline(&mut q.value).desired_width(half_w));
                // Enter searches
                run = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if r.changed() {
                    q.active = false;
                }
            });
            // Search (as Enter does), then what it found
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Button::new(tr("Search")).min_size(vec2(half_w, 0.0)))
                    .on_hover_text(tr(
                        "Highlight the items that match (or press Enter in the value box)",
                    ))
                    .clicked()
                {
                    run = true;
                }
                if q.active {
                    ui.add_space(label_w + field_w - 2.0 * half_w);
                    ui.add(
                        egui::Label::new(
                            RichText::new(trf("{} items found.", &[&q.hits.len()]))
                                .font(crate::fonts::bold(13.0))
                                .color(Color32::from_rgb(0xe0, 0x10, 0x10)),
                        )
                        .wrap(),
                    );
                }
            });
        });
    if run {
        run_query(app);
    }
}

/// Finds the items whose theme value meets the query, and shows that theme
/// on the map.
fn run_query(app: &mut EpanetApp) {
    let Some(target) = eui_core::num::parse(&app.query.value) else {
        app.status = crate::i18n::tr("Enter a numeric value to search for").into();
        return;
    };
    let target = target as f32;
    let op = app.query.op;
    let test = |v: f32| match op {
        0 => v < target,
        1 => (v - target).abs() <= 1e-6 * target.abs().max(1.0),
        _ => v > target,
    };
    app.query.hits = if app.query.nodes {
        let t = app.query.node_theme.unwrap_or(NodeTheme::Pressure);
        app.prefs.node_theme = t;
        // tanks and reservoirs have no demand: zero, as EPANET reports it
        let value = |i: usize| match app.node_theme_value_of(t, i) {
            None if t == NodeTheme::BaseDemand => Some(0.0),
            v => v,
        };
        (0..app.net.nodes.len())
            .filter(|&i| value(i).is_some_and(test))
            .collect()
    } else {
        let t = app.query.link_theme.unwrap_or(LinkTheme::Flow);
        app.prefs.link_theme = t;
        // flows in either direction
        let size = |v: f32| if t == LinkTheme::Flow { v.abs() } else { v };
        (0..app.net.links.len())
            .filter(|&i| app.link_theme_value_of(t, i).map(size).is_some_and(test))
            .collect()
    };
    app.query.active = true;
}

/// The Overview Map (EPANET-UI's `overviewmapframe`): the whole network in
/// gray with a red frame around the part the map shows; clicking or dragging
/// in it moves the map there.
fn overview(app: &mut EpanetApp, ui: &mut Ui) {
    let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    let dark = ui.visuals().dark_mode;
    let p = ui.painter_at(rect);
    p.rect(
        rect,
        0.0,
        if dark {
            ui.visuals().extreme_bg_color
        } else {
            Color32::WHITE
        },
        egui::Stroke::new(1.0, Color32::from_gray(170)),
        egui::StrokeKind::Inside,
    );
    let Some([x0, y0, x1, y1]) = app.bounds() else {
        return;
    };
    let inner = rect.shrink(10.0);
    let s = (inner.width() as f64 / (x1 - x0).max(1e-9))
        .min(inner.height() as f64 / (y1 - y0).max(1e-9));
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let c = inner.center();
    let to_screen =
        |[x, y]: [f64; 2]| egui::pos2(c.x + ((x - cx) * s) as f32, c.y - ((y - cy) * s) as f32);
    let to_world = |q: egui::Pos2| [cx + (q.x - c.x) as f64 / s, cy - (q.y - c.y) as f64 / s];
    let line = egui::Stroke::new(1.0, Color32::from_gray(120));
    app.refresh_geometry();
    // Small links: one per pixel is all the overview can show.
    let mut specks = crate::geometry::Occupancy::new(rect, 1.0);
    for (i, l) in app.net.links.iter().enumerate() {
        let Some((a, b)) = app.geom.ends.get(i).copied().flatten() else {
            continue;
        };
        let (Some(pa), Some(pb)) = (app.net.nodes[a].pos, app.net.nodes[b].pos) else {
            continue;
        };
        if let Some(wb) = app.geom.boxes.get(i).copied().flatten()
            && (wb[2] - wb[0]).max(wb[3] - wb[1]) * s < 2.0
        {
            if specks.claim(to_screen(pa)) {
                p.line_segment([to_screen(pa), to_screen(pb)], line);
            }
            continue;
        }
        let mut pts = vec![to_screen(pa)];
        pts.extend(l.vertices.iter().map(|&v| to_screen(v)));
        pts.push(to_screen(pb));
        p.add(egui::Shape::line(pts, line));
    }
    // the part of the network the map shows
    if let Some(m) = app.export.map_rect {
        let a = to_screen(app.view.to_world(m, m.left_top()));
        let b = to_screen(app.view.to_world(m, m.right_bottom()));
        p.rect_stroke(
            egui::Rect::from_two_pos(a, b),
            0.0,
            egui::Stroke::new(1.5, Color32::from_rgb(0xe0, 0x20, 0x20)),
            egui::StrokeKind::Middle,
        );
    }
    if (resp.clicked() || resp.dragged())
        && let Some(q) = resp.interact_pointer_pos()
    {
        app.view.center_on(to_world(q));
        app.view_mode = ViewMode::Map;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The open theme list, frame after frame, in a window `h` high.
    fn list_rects(msx: &str, h: f32) -> Vec<egui::Rect> {
        let (ctx, mut app) = crate::msx::tests::new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        app.net.msx = Some(eui_core::msx::MsxFile::new("m.msx", msx));
        let combo = std::cell::RefCell::new(None);
        let mut frame = |events: Vec<egui::Event>, t: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, h))),
                events,
                time: Some(t),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| contents(&mut app, ui));
            });
            out.textures_delta.clear();
            let name = crate::i18n::tr(&app.node_theme_name(app.prefs.node_theme)).to_string();
            for c in &out.shapes {
                if let egui::Shape::Text(t) = &c.shape
                    && t.galley.text() == name
                {
                    *combo.borrow_mut() = Some(t.visual_bounding_rect().center());
                }
            }
            ctx.memory(|m| {
                m.areas()
                    .top_layer_id(egui::Order::Foreground)
                    .and_then(|l| m.area_rect(l.id))
                    .unwrap_or(egui::Rect::NOTHING)
            })
        };
        frame(vec![], 0.0);
        let at = combo.borrow().expect("the node theme drop-down");
        let mut ev = vec![egui::Event::PointerMoved(at)];
        for pressed in [true, false] {
            ev.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
        frame(ev, 0.1);
        (0..10)
            .map(|k| frame(vec![], 0.2 + k as f64 * 0.1))
            .collect()
    }

    /// A theme list that needs more room than the window leaves below it
    /// opens there anyway, scrolling, and holds still.
    #[test]
    fn the_theme_list_opens_below_its_button() {
        let msx = eui_core::msx::examples::MSX;
        for h in [250.0, 300.0, 400.0, 900.0] {
            let r = list_rects(msx, h);
            assert!(r.windows(2).all(|w| w[0] == w[1]), "{h}: {r:?}");
            // below the drop-down (at the top of the Themes group), not beside it
            assert_eq!(r[0].left(), 19.0, "{h}: {r:?}");
            assert!(r[0].top() > 100.0 && r[0].bottom() <= h, "{h}: {r:?}");
        }
    }
}
