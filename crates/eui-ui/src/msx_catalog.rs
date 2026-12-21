//! EPANET-MSX models from the KIOS-Research WaterMSXHub catalog
//! (<https://github.com/KIOS-Research/WaterMSXHub>), a page of the
//! Multi-Species Quality Editor (see `msx.rs`). The hub's `database.json` is
//! embedded, and refreshed from GitHub when the page opens. A model loads in
//! the editor, for the open network, or opens with its own as a new project.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use egui::{RichText, Ui};
use eui_core::MsxFile;
use serde::Deserialize;

use crate::app::EpanetApp;
use crate::catalog::{natural_cmp, value_text};
use crate::i18n::{tr, trf};

const SITE: &str = "https://kios-research.github.io/WaterMSXHub/";
const DB_URL: &str =
    "https://raw.githubusercontent.com/KIOS-Research/WaterMSXHub/main/src/database.json";
/// The hub's catalog as it was when the app was built.
const EMBEDDED_DB: &str = include_str!("../assets/msx-models-database.json");

#[derive(Deserialize)]
struct Database {
    resources: BTreeMap<String, Resource>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Resource {
    name: String,
    desc: String,
    year: serde_json::Value,
    tags: Vec<String>,
    species: Vec<String>,
    permalink: String,
    files: Vec<HubFile>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct HubFile {
    name: String,
    role: String,
    url: String,
}

/// One row of the table: a model and one of its MSX files.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    name: String,
    desc: String,
    year: String,
    tags: String,
    species: String,
    msx: HubFile,
    /// The model's network; a few models come without one.
    inp: Option<HubFile>,
    /// The model's page on the hub's website.
    page: Option<String>,
}

/// A downloaded model: its MSX file and, to open as a project, its network.
pub struct Model {
    msx: (String, Vec<u8>),
    inp: Option<(String, Vec<u8>)>,
}

enum Reply {
    Database(Database),
    Model(Model),
    Error(String),
}

type Inbox = Arc<Mutex<Vec<Reply>>>;

#[derive(Default)]
pub struct MsxCatalogState {
    rows: Vec<Row>,
    filter: String,
    /// Shows the list from its start, not where it was last scrolled to.
    pub from_start: bool,
    refreshed: bool,
    busy: Option<String>,
    error: Option<String>,
    inbox: Inbox,
}

fn parse_db(json: &str) -> Option<Database> {
    serde_json::from_str(json).ok()
}

/// Copies of a model that differ in the `COMPILER` option only, which the
/// engine leaves out (see `eui-engine`): they would run the same.
fn compiler_copy(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with("-gc.msx") || name.ends_with("-vc.msx")
}

fn build_rows(db: &Database) -> Vec<Row> {
    let mut rows = Vec::new();
    for r in db.resources.values() {
        let inp = r.files.iter().find(|f| f.role == "inp");
        for msx in &r.files {
            if msx.role != "msx" || compiler_copy(&msx.name) {
                continue;
            }
            rows.push(Row {
                name: r.name.clone(),
                desc: r.desc.clone(),
                year: value_text(&r.year).unwrap_or_default(),
                tags: r.tags.join(", "),
                species: r.species.join(", "),
                msx: msx.clone(),
                inp: inp.cloned(),
                page: (!r.permalink.is_empty()).then(|| format!("{SITE}{}", r.permalink)),
            });
        }
    }
    // stable: a model's main file stays before its others
    rows.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    rows
}

fn send(inbox: &Inbox, ctx: &egui::Context, reply: Reply) {
    if let Ok(mut q) = inbox.lock() {
        q.push(reply);
    }
    ctx.request_repaint();
}

/// Downloads `url` and gives its bytes, or what went wrong, to `done`.
fn fetch(url: &str, done: impl FnOnce(Result<Vec<u8>, String>) + Send + 'static) {
    let mut req = ehttp::Request::get(url.replace(' ', "%20"));
    req.headers.insert("Accept", "*/*");
    ehttp::fetch(req, move |res| {
        done(match res {
            Ok(r) if r.ok => Ok(r.bytes),
            Ok(r) => Err(format!("{} {}", r.status, r.status_text)),
            Err(e) => Err(e),
        });
    });
}

/// Downloads the MSX file, then (if given) its network.
fn fetch_model(inbox: &Inbox, ctx: &egui::Context, msx: HubFile, inp: Option<HubFile>) {
    let (inbox, ctx) = (inbox.clone(), ctx.clone());
    fetch(&msx.url.clone(), move |res| {
        let msx = match res {
            Ok(bytes) => (msx.name, bytes),
            Err(e) => return send(&inbox, &ctx, Reply::Error(e)),
        };
        let Some(inp) = inp else {
            return send(&inbox, &ctx, Reply::Model(Model { msx, inp: None }));
        };
        fetch(&inp.url.clone(), move |res| {
            let reply = match res {
                Ok(bytes) => Reply::Model(Model {
                    msx,
                    inp: Some((inp.name, bytes)),
                }),
                Err(e) => Reply::Error(e),
            };
            send(&inbox, &ctx, reply);
        });
    });
}

/// Takes in finished downloads and opens a downloaded model.
pub fn poll(app: &mut EpanetApp) {
    let replies: Vec<Reply> = app
        .msx_catalog
        .inbox
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();
    for r in replies {
        let cat = &mut app.msx_catalog;
        match r {
            Reply::Database(db) => cat.rows = build_rows(&db),
            Reply::Error(e) => {
                cat.busy = None;
                cat.error = Some(trf("Download failed: {}", &[&e]));
            }
            Reply::Model(m) => {
                cat.busy = None;
                open(app, m);
            }
        }
    }
}

/// Opens a network with an EPANET-MSX file for it, both downloaded.
pub(crate) fn open_with_network(
    app: &mut EpanetApp,
    msx: (String, Vec<u8>),
    inp: (String, Vec<u8>),
) {
    open(
        app,
        Model {
            msx,
            inp: Some(inp),
        },
    );
}

/// Opens a model with its network, or loads it in the editor.
fn open(app: &mut EpanetApp, model: Model) {
    let (name, bytes) = model.msx;
    let Some((inp, text)) = model.inp else {
        crate::msx::load_in_editor(app, &name, &bytes);
        return;
    };
    if app.pending_document.is_some() {
        // refused, and says why; the MSX file waiting there stays with its own
        app.load_document(&inp, &crate::io::decode_text(&text), None);
        return;
    }
    crate::msx::drop_editor(app);
    let msx = MsxFile::new(&name, &crate::io::decode_text(&bytes));
    app.msx.pending = Some(msx);
    app.load_document(&inp, &crate::io::decode_text(&text), None);
    if app.pending_document.is_none() {
        // taken by the network; or that could not be read, and the MSX file
        // must not go to the next one opened
        app.msx.pending = None;
    }
}

fn matches(r: &Row, filter: &str) -> bool {
    let inp = r.inp.as_ref().map_or("", |f| f.name.as_str());
    filter.is_empty()
        || [&r.name, &r.desc, &r.tags, &r.species, &r.msx.name]
            .into_iter()
            .map(String::as_str)
            .chain([inp])
            .any(|t| t.to_ascii_lowercase().contains(filter))
}

/// Fills the table, from the embedded catalog first, then from the hub's.
fn prepare(cat: &mut MsxCatalogState, ctx: &egui::Context) {
    if cat.rows.is_empty() {
        cat.rows = parse_db(EMBEDDED_DB)
            .as_ref()
            .map(build_rows)
            .unwrap_or_default();
    }
    if !cat.refreshed {
        cat.refreshed = true;
        let (inbox, ctx) = (cat.inbox.clone(), ctx.clone());
        fetch(DB_URL, move |res| {
            // A failed refresh is silent: the embedded catalog stays.
            if let Some(db) = res
                .ok()
                .and_then(|b| parse_db(&String::from_utf8_lossy(&b)))
            {
                send(&inbox, &ctx, Reply::Database(db));
            }
        });
    }
}

fn search(cat: &mut MsxCatalogState, ui: &mut Ui) {
    ui.label(tr("Search:"));
    let edit = ui.add(
        egui::TextEdit::singleline(&mut cat.filter)
            .desired_width(260.0)
            .hint_text(tr("Name, file, chemistry or species…")),
    );
    cat.from_start |= edit.changed();
}

/// The line under the table: the download, its error, or the count.
fn footer(cat: &MsxCatalogState, ui: &mut Ui, shown: usize) {
    if let Some(name) = &cat.busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(trf("Downloading {}…", &[&name]));
        });
    } else if let Some(e) = &cat.error {
        ui.label(RichText::new(e).color(egui::Color32::from_rgb(0xc0, 0x30, 0x30)));
    } else {
        ui.label(
            RichText::new(trf("{} of {} MSX files", &[&shown, &cat.rows.len()]))
                .small()
                .weak(),
        );
    }
}

/// The models of WaterMSXHub, on the editor's first page or, for another
/// model, on their own: a click on an MSX file loads it in the editor, one on
/// a network opens the two as a new project.
pub fn models(app: &mut EpanetApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let changed = crate::msx::editor_changed(app);
    let cat = &mut app.msx_catalog;
    prepare(cat, &ctx);
    // the list takes what the search and the footer leave of the page
    let height = (ui.available_height() - 70.0).max(220.0);
    let name_width = 212.0 + (ui.available_width() - 640.0).max(0.0);
    ui.horizontal(|ui| {
        if app.msx.page == crate::msx::Page::Hub {
            if ui.button(tr("Back")).clicked() {
                app.msx.page = crate::msx::Page::General;
            }
            ui.add_space(8.0);
        }
        search(cat, ui);
        ui.add_space(8.0);
        ui.hyperlink_to("WaterMSXHub ↗", SITE);
    });
    ui.add_space(6.0);
    let filter = cat.filter.trim().to_ascii_lowercase();
    let shown = cat.rows.iter().filter(|r| matches(r, &filter)).count();
    let idle = cat.busy.is_none();
    let mut pick = None;
    ui.scope(|ui| {
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        ui.spacing_mut().scroll.bar_width = 8.0;
        let mut area = egui::ScrollArea::vertical();
        if std::mem::take(&mut cat.from_start) {
            area = area.vertical_scroll_offset(0.0);
        }
        area.max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Grid::new("msx_editor_models")
                    .num_columns(4)
                    .striped(true)
                    .spacing([8.0, 8.0])
                    .show(ui, |ui| {
                        for h in ["Model", "Load in the editor", "Open with its network", ""] {
                            ui.label(RichText::new(tr(h)).font(crate::fonts::bold(13.0)));
                        }
                        ui.end_row();
                        for r in cat.rows.iter().filter(|r| matches(r, &filter)) {
                            ui.scope(|ui| {
                                ui.set_max_width(name_width);
                                ui.add(egui::Label::new(&r.name).truncate())
                                    .on_hover_text(format!(
                                        "{}\n{}",
                                        r.desc,
                                        trf("Species: {}", &[&r.species])
                                    ));
                            });
                            if ui
                                .add_enabled(idle, egui::Link::new(&r.msx.name))
                                .on_hover_text(tr(
                                    "Use this model with the open network, in place of its MSX file. Node and pipe IDs in the model must exist in the network",
                                ))
                                .clicked()
                            {
                                pick = Some((r.msx.clone(), None));
                            }
                            if let Some(inp) = &r.inp {
                                if ui
                                    .add_enabled(idle && !changed, egui::Link::new(&inp.name))
                                    .on_hover_text(tr(
                                        "Open this network and the model as a new project",
                                    ))
                                    .on_disabled_hover_text(tr(
                                        "Save or cancel your changes in the editor first",
                                    ))
                                    .clicked()
                                {
                                    pick = Some((r.msx.clone(), r.inp.clone()));
                                }
                            } else {
                                ui.label(RichText::new("–").weak());
                            }
                            if let Some(page) = &r.page {
                                ui.hyperlink_to("↗", page).on_hover_text(tr(
                                    "Description, reference and license on WaterMSXHub",
                                ));
                            } else {
                                ui.label("");
                            }
                            ui.end_row();
                        }
                    });
                if shown == 0 {
                    ui.add_space(12.0);
                    ui.label(RichText::new(tr("No matching models.")).weak());
                }
            });
    });
    if let Some((msx, inp)) = pick {
        cat.busy = Some(msx.name.clone());
        cat.error = None;
        fetch_model(&cat.inbox, &ctx, msx, inp);
    }
    ui.add_space(4.0);
    footer(cat, ui, shown);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Dialog;
    use crate::msx::tests::new_app;
    use eui_core::msx::examples;

    fn model(inp: Option<&str>) -> Model {
        Model {
            msx: ("example.msx".into(), examples::MSX.into()),
            inp: inp.map(|t| ("example.inp".into(), t.into())),
        }
    }

    #[test]
    fn rows_from_the_embedded_catalog() {
        let db = parse_db(EMBEDDED_DB).expect("embedded database parses");
        let rows = build_rows(&db);
        for r in db.resources.values() {
            assert!(rows.iter().any(|x| x.name == r.name), "{} missing", r.name);
        }
        for r in &rows {
            assert!(r.msx.url.starts_with("https://") && r.msx.url.ends_with(&r.msx.name));
            assert!(r.page.as_deref().unwrap().starts_with(SITE));
            assert!(!compiler_copy(&r.msx.name));
        }
        let open_dbp = rows.iter().find(|r| r.msx.name == "OpenDBP.msx").unwrap();
        assert_eq!(open_dbp.inp.as_ref().unwrap().name, "CY-DBP_v2.inp");
        assert!(matches(open_dbp, "thms") && matches(open_dbp, "cy-dbp_v2"));
        assert!(!matches(open_dbp, "arsenic"));
        // a model without a network can only join an open one
        assert!(rows.iter().any(|r| r.inp.is_none()));
    }

    #[test]
    fn a_model_opens_with_its_network() {
        let (_ctx, mut app) = new_app();
        open(&mut app, model(Some(examples::INP)));
        assert_eq!(app.net.nodes.len(), 5);
        assert_eq!(app.net.msx.as_ref().unwrap().name, "example.msx");
        assert!(app.msx.enabled && app.msx.pending.is_none());
        assert_eq!(app.dialog, Dialog::None);
    }

    #[test]
    fn the_editor_takes_a_model() {
        let (_ctx, mut app) = new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        crate::msx::open_editor(&mut app);
        app.msx.page = crate::msx::Page::Hub;
        assert!(!crate::msx::editor_changed(&app));
        open(&mut app, model(None));
        // shown in the editor; the project's only with Save and Close
        assert_eq!(app.msx.page, crate::msx::Page::General);
        assert_eq!(app.dialog, Dialog::Msx);
        assert!(app.net.msx.is_none() && !crate::msx::editor_changed(&app));
        // the editor closed during the download: the project is left alone
        crate::msx::drop_editor(&mut app);
        app.dialog = Dialog::None;
        open(&mut app, model(None));
        assert!(app.net.msx.is_none());
        // with its network, from the editor: a new project
        crate::msx::open_editor(&mut app);
        open(&mut app, model(Some(examples::INP)));
        assert_eq!((app.net.nodes.len(), app.dialog), (5, Dialog::None));
        assert!(app.net.msx.is_some());
    }

    #[test]
    fn unsaved_changes_are_asked_about_first() {
        let (_ctx, mut app) = new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        app.dirty = true;
        open(&mut app, model(Some(examples::INP)));
        assert_eq!(app.dialog, Dialog::ConfirmReplace);
        assert!(app.net.msx.is_none());
        app.resolve_document_change(1);
        assert_eq!(app.net.msx.as_ref().unwrap().name, "example.msx");
    }

    /// The list opens at its start, wherever it was scrolled to before.
    #[test]
    fn the_list_opens_at_its_start() {
        let (ctx, mut app) = new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        let mut time = 0.0;
        let mut top = |app: &mut crate::app::EpanetApp, wheel: f32| {
            let mut top = f32::NAN;
            for k in 0..30 {
                let mut events = vec![egui::Event::PointerMoved(egui::pos2(700.0, 500.0))];
                if k == 2 && wheel != 0.0 {
                    events.push(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, wheel),
                        phase: egui::TouchPhase::Move,
                        modifiers: Default::default(),
                    });
                }
                let screen = egui::vec2(1400.0, 900.0);
                time += 1.0 / 60.0;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
                    time: Some(time),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| crate::dialogs::show(app, ui.ctx()));
                out.textures_delta.clear();
                for c in &out.shapes {
                    if let egui::Shape::Text(t) = &c.shape
                        && t.galley.text() == "Load in the editor"
                    {
                        top = t.pos.y;
                    }
                }
            }
            top
        };
        crate::msx::open_editor(&mut app);
        let start = top(&mut app, 0.0);
        assert!(top(&mut app, -12.0) < start - 5.0);
        crate::msx::drop_editor(&mut app);
        crate::msx::open_editor(&mut app);
        assert_eq!(top(&mut app, 0.0), start);
    }
}
