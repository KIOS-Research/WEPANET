//! Status bar, as in EPANET-UI's `statusframe.lfm`: fixed-width cells for
//! Auto-Length | Flow | Pressure | Head Loss | Demands | Quality | results | X,Y.

use egui::{Align2, Color32, FontId, Sense, Stroke, Ui, vec2};

use crate::app::EpanetApp;
use crate::i18n::tr;
use crate::style;

/// One fixed-width cell with centered text and a divider on its right.
fn cell(ui: &mut Ui, width: f32, text: &str, fill: Option<Color32>) -> egui::Response {
    let h = ui.available_height();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    let v = ui.visuals();
    let mut fg = v.text_color();
    if let Some(f) = fill {
        ui.painter()
            .rect_filled(rect.shrink2(vec2(0.0, 1.0)), 0.0, f);
        fg = Color32::BLACK;
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        tr(text),
        FontId::proportional(13.0),
        fg,
    );
    ui.painter().vline(
        rect.right(),
        rect.y_range(),
        Stroke::new(1.0, v.widgets.noninteractive.bg_stroke.color),
    );
    resp
}

/// The results cell: whether there are results and whether they are current.
fn results_cell(app: &EpanetApp, ui: &mut Ui) {
    let (text, fill) = if app.run_error.is_some() {
        ("Analysis Failed", Some(Color32::from_rgb(0xff, 0x8a, 0x80)))
    } else if app.results_stale() {
        ("Results Need Updating", Some(style::RESULTS_STALE))
    } else if app.results.is_some() {
        ("Results are Current", Some(style::RESULTS_CURRENT))
    } else {
        ("No Results", None)
    };
    cell(ui, RESULTS_W, text, fill);
}

const RESULTS_W: f32 = 210.0;

/// The results cell while an analysis runs: the hour it has reached and a
/// button that stops it; a click elsewhere in the cell shows Run Status.
fn running(app: &mut EpanetApp, ui: &mut Ui) {
    let Some(run) = &app.run else { return };
    let text = match run.progress() {
        Some(p) => crate::i18n::trf("Analyzing… hour {}", &[&p.hour]),
        None => tr("Analyzing…").to_string(),
    };
    let resp = cell(ui, RESULTS_W, &text, Some(Color32::from_gray(205)))
        .interact(Sense::click())
        .on_hover_text(tr("Click to show the Run Status"));
    let stop = egui::Rect::from_center_size(
        egui::pos2(resp.rect.right() - 14.0, resp.rect.center().y),
        vec2(18.0, 18.0),
    );
    let stop_resp = ui
        .interact(stop, ui.id().with("stop_run"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr("Stop the analysis"));
    let fill = if stop_resp.hovered() {
        Color32::from_rgb(0xb0, 0x20, 0x20)
    } else {
        Color32::from_rgb(0x60, 0x60, 0x60)
    };
    ui.painter()
        .rect_filled(stop.shrink(4.0), egui::CornerRadius::same(1), fill);
    if stop_resp.clicked() {
        run.cancel();
    } else if resp.clicked() {
        app.dialog = crate::app::Dialog::RunStatus;
    }
}

pub fn show(app: &mut EpanetApp, ui: &mut Ui) {
    egui::Panel::bottom("status")
        .exact_size(28.0)
        .frame(
            egui::Frame::NONE
                .fill(ui.visuals().panel_fill)
                .inner_margin(egui::Margin::symmetric(6, 0)),
        )
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.horizontal_centered(|ui| {
                ui.allocate_ui(vec2(120.0, ui.available_height()), |ui| {
                    crate::widgets::checkbox(ui, &mut app.prefs.auto_length, "Auto-Length")
                        .on_hover_text(crate::i18n::tr("Compute pipe lengths from map coordinates when nodes move"));
                });
                let (r, _) =
                    ui.allocate_exact_size(vec2(1.0, ui.available_height()), Sense::hover());
                ui.painter().vline(
                    r.left(),
                    r.y_range(),
                    Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
                );

                cell(
                    ui,
                    112.0,
                    &format!("{}: {}", tr("Flow"), app.net.flow_units().to_lowercase()),
                    None,
                );
                cell(
                    ui,
                    128.0,
                    &format!("{}: {}", tr("Pressure"), app.pressure_units()),
                    None,
                );
                cell(
                    ui,
                    140.0,
                    &format!(
                        "{}: {}",
                        tr("Head Loss"),
                        app.net
                            .option("OPTIONS", "HEADLOSS")
                            .unwrap_or_else(|| "H-W".into())
                    ),
                    None,
                );
                cell(
                    ui,
                    140.0,
                    &format!(
                        "{}: {}",
                        tr("Demands"),
                        app.net
                            .option("OPTIONS", "DEMAND MODEL")
                            .unwrap_or_else(|| "DDA".into())
                    ),
                    None,
                );
                let (model, ..) = eui_core::props::quality_parts(&app.net);
                let q = match model.as_str() {
                    "Trace" => "Source Trace".to_string(),
                    m => m.to_string(),
                };
                // EPANET-MSX replaces the single species quality when it runs
                let msx = app.net.msx.as_ref().filter(|_| app.msx.enabled);
                let resp = match msx {
                    Some(_) => cell(
                        ui,
                        190.0,
                        &format!("{}: EPANET-MSX", tr("Quality")),
                        Some(Color32::from_rgb(0xd4, 0xed, 0xda)),
                    )
                    .on_hover_text(tr("EPANET-MSX runs with each analysis — click to edit")),
                    None => cell(ui, 190.0, &format!("{}: {}", tr("Quality"), tr(&q)), None),
                };
                if msx.is_some() && resp.interact(Sense::click()).clicked() {
                    crate::msx::open_editor(app);
                }
                if app.is_running() {
                    running(app, ui);
                } else {
                    results_cell(app, ui);
                }
                let crs = match crate::basemap::crs_def(app) {
                    Some(c) if c.starts_with("EPSG:") => c,
                    Some(_) => tr("Custom").to_string(),
                    None => tr("Not set").to_string(),
                };
                if cell(ui, 150.0, &format!("CRS: {crs}"), None)
                    .interact(Sense::click())
                    .on_hover_text(tr(
                        "The coordinate reference system of the project's coordinates, saved in its file — click to set it",
                    ))
                    .clicked()
                {
                    crate::basemap::open_crs(app);
                }
                let xy = match app.cursor {
                    Some([x, y]) => format!("  X,Y: {x:.3}, {y:.3}"),
                    None => "  X,Y:".into(),
                };
                ui.label(xy);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // in the room left, cut short rather than over the coordinates
                    ui.add(egui::Label::new(egui::RichText::new(&app.status).weak()).truncate())
                        .on_hover_text(&app.status);
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The status bar stops a running analysis, and shows Run Status again.
    #[test]
    fn the_status_bar_stops_the_analysis() {
        let (ctx, mut app) = crate::msx::tests::new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        // long enough to be stopped on the way
        app.net.set_option("TIMES", "DURATION", "20000:00");
        app.net.set_option("TIMES", "HYDRAULIC TIMESTEP", "0:01");
        app.run_simulation(&ctx);
        app.dialog = crate::app::Dialog::None;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 200.0));
        let frame = |app: &mut EpanetApp, events: Vec<egui::Event>, t: f64| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                time: Some(t),
                ..Default::default()
            };
            let mut stop = None;
            let mut out = ctx.run_ui(input, |ui| show(app, ui));
            out.textures_delta.clear();
            // the stop button: the dark square at the right of the results cell
            for c in &out.shapes {
                if let egui::Shape::Rect(r) = &c.shape
                    && r.rect.width() == 10.0
                    && r.rect.height() == 10.0
                {
                    stop = Some(r.rect.center());
                }
            }
            stop
        };
        let click = |at: egui::Pos2| {
            let mut ev = vec![egui::Event::PointerMoved(at)];
            for pressed in [true, false] {
                ev.push(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            ev
        };
        let stop = frame(&mut app, vec![], 0.0).expect("a stop button while running");
        // a click beside it shows Run Status again
        frame(&mut app, click(stop - vec2(80.0, 0.0)), 0.1);
        assert_eq!(app.dialog, crate::app::Dialog::RunStatus);
        assert!(app.is_running());
        frame(&mut app, click(stop), 0.2);
        crate::msx::tests::finish_run(&mut app);
        assert_eq!(app.status, "Analysis cancelled");
        assert!(app.results.is_none());
        assert!(frame(&mut app, vec![], 0.3).is_none());
    }
}
