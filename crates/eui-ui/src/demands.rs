//! EPANET-UI's Demand Categories editor: the base demands of a junction,
//! each with its time pattern and the name of its category.

use egui::{Color32, RichText, Ui, vec2};
use eui_core::{DemandCategory, NodeKind, num};

use crate::app::{Dialog, EpanetApp};
use crate::i18n::{tr, trf};

/// Rows shown at least; a junction with more demands gets one for each, and
/// an empty one after them.
const MIN_ROWS: usize = 10;

const ROW_H: f32 = 24.0;
const NUMBER_W: f32 = 40.0;
const COLUMN_W: f32 = 125.0;

/// The editor's working copy.
#[derive(Clone, Debug, PartialEq)]
pub struct DemandsEdit {
    /// ID of the junction.
    node: String,
    pub rows: Vec<DemandCategory>,
    error: Option<String>,
}

impl DemandsEdit {
    /// The title of the editor's window.
    pub fn title(&self) -> String {
        trf("Demand Categories for Junction {}", &[&self.node])
    }
}

/// Opens the editor for a junction.
pub fn open(app: &mut EpanetApp, node: usize) {
    let mut rows = app.net.demands(node);
    for r in &mut rows {
        r.base = crate::style::show_num(&r.base);
    }
    rows.resize((rows.len() + 1).max(MIN_ROWS), DemandCategory::default());
    app.demands_edit = Some(DemandsEdit {
        node: app.net.nodes[node].id.clone(),
        rows,
        error: None,
    });
    app.dialog = Dialog::DemandsEditor;
}

/// The demands entered, without the blank rows.
fn entered(app: &EpanetApp, e: &DemandsEdit) -> Result<Vec<DemandCategory>, String> {
    let patterns = app.net.time_patterns();
    let mut out = Vec::new();
    for (k, r) in e.rows.iter().enumerate() {
        let mut d = DemandCategory {
            base: num::normalize(&r.base),
            pattern: r.pattern.trim().to_string(),
            // a semicolon would start a comment in the input file
            name: r.name.trim().replace(';', ","),
        };
        if d == DemandCategory::default() {
            continue;
        }
        if d.base.is_empty() {
            d.base = "0".into();
        } else if !d.base.parse::<f64>().is_ok_and(f64::is_finite) {
            return Err(trf("Invalid Demand value in row {}", &[&(k + 1)]));
        }
        if !d.pattern.is_empty() && !patterns.iter().any(|p| p.id == d.pattern) {
            return Err(trf("Invalid Pattern name in row {}", &[&(k + 1)]));
        }
        out.push(d);
    }
    Ok(out)
}

/// Gives the junction the demands entered.
fn apply(app: &mut EpanetApp, node: usize, e: &DemandsEdit) -> Result<(), String> {
    let demands = entered(app, e)?;
    if demands != app.net.demands(node) {
        app.checkpoint();
        app.net.set_demands(node, &demands);
        app.buffer_owner = None;
    }
    Ok(())
}

/// The table of demands. Returns the row whose pattern is to be selected.
fn table(ui: &mut Ui, rows: &mut [DemandCategory]) -> Option<usize> {
    let mut pick = None;
    egui::Grid::new("demand_categories_head")
        .spacing([4.0, 2.0])
        .show(ui, |ui| {
            ui.add_sized([NUMBER_W, ROW_H], egui::Label::new(""));
            for h in [tr("Base Demand"), tr("Time Pattern"), tr("Category")] {
                ui.add_sized(
                    [COLUMN_W, ROW_H],
                    egui::Label::new(RichText::new(h).strong()),
                );
            }
        });
    // all the rows at once, as far as the screen has room for them
    let height =
        (MIN_ROWS as f32 * (ROW_H + 2.0)).min((ui.ctx().content_rect().height() - 220.0).max(60.0));
    egui::ScrollArea::vertical()
        .min_scrolled_height(height)
        .max_height(height)
        .show(ui, |ui| {
            egui::Grid::new("demand_categories")
                .spacing([4.0, 2.0])
                .show(ui, |ui| {
                    for (k, r) in rows.iter_mut().enumerate() {
                        ui.add_sized([NUMBER_W, ROW_H], egui::Label::new((k + 1).to_string()));
                        let size = [COLUMN_W, ROW_H];
                        ui.add_sized(size, egui::TextEdit::singleline(&mut r.base));
                        ui.allocate_ui_with_layout(
                            size.into(),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if ui
                                    .small_button("…")
                                    .on_hover_text(tr("Select a time pattern"))
                                    .clicked()
                                {
                                    pick = Some(k);
                                }
                                ui.add_sized(
                                    [ui.available_width(), ROW_H],
                                    egui::TextEdit::singleline(&mut r.pattern),
                                );
                            },
                        );
                        ui.add_sized(size, egui::TextEdit::singleline(&mut r.name));
                        ui.end_row();
                    }
                });
        });
    pick
}

/// The Demand Categories editor. Returns true to close.
pub fn dialog(app: &mut EpanetApp, ui: &mut Ui) -> bool {
    let Some(mut e) = app.demands_edit.take() else {
        return true;
    };
    let Some(node) = app
        .net
        .node_index(&e.node)
        .filter(|&i| app.net.nodes[i].kind == NodeKind::Junction)
    else {
        return true;
    };
    ui.set_min_width(NUMBER_W + 3.0 * (COLUMN_W + 4.0));
    let pick = table(ui, &mut e.rows);
    if let Some(err) = &e.error {
        ui.add_space(6.0);
        ui.label(RichText::new(err).color(Color32::from_rgb(0xc0, 0x39, 0x2b)));
    }
    ui.add_space(12.0);
    let mut close = false;
    ui.horizontal(|ui| {
        let button = |text| egui::Button::new(text).min_size(vec2(76.0, 26.0));
        if ui.add(button(tr("Help"))).clicked() {
            crate::help::open(ui.ctx(), "Demand Categories");
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(button(tr("Cancel"))).clicked() {
                close = true;
            }
            if ui.add(button(tr("OK"))).clicked() {
                match apply(app, node, &e) {
                    Ok(()) => close = true,
                    Err(err) => e.error = Some(err),
                }
            }
        });
    });
    if !close {
        app.demands_edit = Some(e);
        if let Some(row) = pick {
            crate::forms::open_patterns(app, crate::forms::Pick::DemandPattern(row));
        }
    }
    close
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2, Rect};

    /// Draws the open dialog twice (the second time with `events`) and
    /// returns its texts and where they are.
    fn frame(app: &mut EpanetApp, ctx: &egui::Context, events: Vec<Event>) -> Vec<(String, Rect)> {
        let mut texts = Vec::new();
        for events in [Vec::new(), events] {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| crate::dialogs::show(app, ui.ctx()));
            out.textures_delta.clear();
            texts = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some((
                        t.galley.text().to_string(),
                        t.visual_bounding_rect().intersect(c.clip_rect),
                    )),
                    _ => None,
                })
                .collect();
        }
        texts
    }

    fn click(app: &mut EpanetApp, ctx: &egui::Context, text: &str) {
        frame(app, ctx, Vec::new()); // a window just opened takes its place
        let pos = frame(app, ctx, Vec::new())
            .into_iter()
            .find(|(t, _)| t == text)
            .unwrap_or_else(|| panic!("{text} is not shown"))
            .1
            .center();
        for pressed in [true, false] {
            let button = Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(app, ctx, vec![Event::PointerMoved(pos), button]);
        }
    }

    #[test]
    fn shows_and_edits_the_categories() {
        let (ctx, mut app) = crate::msx::tests::new_app();
        let inp = eui_core::examples::NET1.replace(
            "[DEMANDS]",
            "[DEMANDS]\n 22 0.01993 1 ;Homes\n 22 37 1 ;Shops",
        );
        app.load_example("Net1", &inp);
        let j = app.net.node_index("22").unwrap();
        open(&mut app, j);
        let t = frame(&mut app, &ctx, Vec::new());
        let at = |s: &str| {
            let r = t.iter().find(|(x, _)| x == s);
            r.unwrap_or_else(|| panic!("{s} missing from {t:?}")).1
        };
        assert!(at("Demand Categories for Junction 22").is_positive());
        assert!(at("10").is_positive(), "ten rows are in view");
        assert!(at("Homes").top() < at("Shops").top());
        let column = at("Category").center().x;
        assert!((column - at("Homes").left()).abs() < COLUMN_W / 2.0 + 4.0);

        // OK without a change is not an edit
        click(&mut app, &ctx, "OK");
        assert_eq!(app.dialog, Dialog::None);
        assert!(!app.can_undo());

        // a third category; its pattern is chosen in the selector
        open(&mut app, j);
        let e = app.demands_edit.as_mut().unwrap();
        e.rows[2].base = "0,5".into();
        e.rows[2].name = "Parks".into();
        crate::forms::open_patterns(&mut app, crate::forms::Pick::DemandPattern(2));
        click(&mut app, &ctx, "Demand Pattern");
        click(&mut app, &ctx, "OK");
        assert_eq!(app.dialog, Dialog::DemandsEditor);
        click(&mut app, &ctx, "OK");
        assert_eq!(app.dialog, Dialog::None);
        assert!(app.can_undo());
        let d = app.net.demands(j);
        assert_eq!(d.len(), 3);
        assert_eq!(
            (&*d[2].base, &*d[2].pattern, &*d[2].name),
            ("0.5", "1", "Parks")
        );
    }

    #[test]
    fn invalid_rows_keep_the_editor_open() {
        let (ctx, mut app) = crate::msx::tests::new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        let j = app.net.node_index("22").unwrap();
        for (base, pattern, error) in [
            ("abc", "", "Invalid Demand value in row 2"),
            ("1", "none", "Invalid Pattern name in row 2"),
        ] {
            open(&mut app, j);
            let e = app.demands_edit.as_mut().unwrap();
            e.rows[1].base = base.into();
            e.rows[1].pattern = pattern.into();
            click(&mut app, &ctx, "OK");
            assert_eq!(app.dialog, Dialog::DemandsEditor);
            let t = frame(&mut app, &ctx, Vec::new());
            assert!(t.iter().any(|(x, _)| x == error), "{t:?}");
            assert_eq!(app.net.demands(j).len(), 1);
        }
    }
}
