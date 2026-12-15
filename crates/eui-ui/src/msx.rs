//! EPANET-MSX, the multi-species extension of EPANET, in the app.
//!
//! The project's MSX input file lives with the network ([`Network::msx`]), so
//! undo, renaming and deleting elements and saving cover it. Its species are
//! set up like EPANET's water quality: per node an initial concentration and
//! a source, per pipe an initial concentration, per pipe and tank the model's
//! parameters, all in the Property Editor (see `explorer.rs`). The
//! EPANET-MSX dialog loads, writes or edits the file, sets the global initial
//! concentrations and the coefficients, lists the sources, and explores the
//! results: a species on the map at the time shown or as its minimum,
//! maximum or mean, and plots of species at chosen nodes.
//!
//! [`Network::msx`]: eui_core::Network::msx

use egui::{RichText, Ui};
use eui_core::msx::SECTIONS;
use eui_core::msx_check::MsxIssue;
use eui_core::{MsxFile, MsxModel, SimResults};

use crate::app::EpanetApp;
use crate::icons::Icon;

/// A page of the Multi-Species Quality Editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    /// The file, what is in it and whether it runs.
    #[default]
    General,
    /// The models of the WaterMSXHub catalog, to load one.
    Hub,
    /// The title of the model.
    Title,
    /// A section of the file as a table (index into [`SECTIONS`]).
    Section(usize),
}

#[derive(Default)]
pub struct MsxState {
    /// Run EPANET-MSX with each analysis (if the project has an MSX file).
    pub enabled: bool,
    /// The text being edited in the dialog.
    pub edit: Option<String>,
    /// The MSX file of a project being opened, attached to its network once
    /// it replaces the current one.
    pub pending: Option<MsxFile>,
    pub page: Page,
    /// The editor's working copy of the MSX file (Save makes it the
    /// project's, Cancel drops it).
    work: Option<MsxFile>,
    /// The text of the working copy as a WaterMSXHub model filled it in.
    hub_text: Option<String>,
    /// The table being edited: section, rows (the comment last).
    draft: Option<(usize, Vec<Vec<String>>)>,
    /// The row selected in the table, and a copied row.
    row: Option<usize>,
    clip: Option<Vec<String>>,
    /// What Validate Model found, and the text it checked.
    checked: Option<(String, Vec<MsxIssue>)>,
    inbox: crate::io::Inbox,
}

/// What a new MSX file starts with: a single decaying species.
const TEMPLATE: &str = "\
[TITLE]
Chlorine decay

[OPTIONS]
  AREA_UNITS  M2        ;pipe wall area units
  RATE_UNITS  HR        ;reaction rates per hour
  SOLVER      RK5       ;Runge-Kutta 5th order
  TIMESTEP    300       ;water quality time step (sec)

[SPECIES]
  BULK  CL2  MG         ;free chlorine (mg/L)

[COEFFICIENTS]
  CONSTANT  Kb  0.3     ;bulk decay rate (1/hr)

[PIPES]
  RATE  CL2  -Kb*CL2

[TANKS]
  RATE  CL2  -Kb*CL2

[QUALITY]
  GLOBAL  CL2  0.0      ;initial concentration everywhere

[SOURCES]
";

/// The MSX text to run with an analysis, if any.
pub fn run_input(app: &EpanetApp) -> Option<String> {
    app.net
        .msx
        .as_ref()
        .filter(|_| app.msx.enabled)
        .map(|m| m.text.clone())
}

/// Makes `file` the project's MSX file, as an edit (undo takes it back).
pub fn set_file(app: &mut EpanetApp, file: Option<MsxFile>) {
    app.checkpoint();
    app.msx.enabled = file.is_some();
    app.net.msx = file;
    app.msx.edit = None;
    forget_legends(app);
}

/// Changes the project's MSX file, as an edit; `f` returns an error to
/// leave it as it was.
pub fn edit(
    app: &mut EpanetApp,
    f: impl FnOnce(&mut MsxFile) -> Result<(), String>,
) -> Result<(), String> {
    let Some(mut m) = app.net.msx.clone() else {
        return Err("the project has no MSX file".into());
    };
    f(&mut m)?;
    if app.net.msx.as_ref() != Some(&m) {
        app.checkpoint();
        app.net.msx = Some(m);
    }
    Ok(())
}

/// Species legends belong to one MSX model.
pub fn forget_legends(app: &mut EpanetApp) {
    use crate::style::{LinkTheme, NodeTheme};
    app.prefs
        .node_legends
        .retain(|t, _| !matches!(t, NodeTheme::Msx(_)));
    app.prefs
        .link_legends
        .retain(|t, _| !matches!(t, LinkTheme::Msx(_)));
}

/// The MSX file of the project at `path` (same name, `.msx`), if there is
/// one: EPANET-MSX projects keep the two files side by side.
#[cfg(not(target_arch = "wasm32"))]
pub fn sibling_file(path: &std::path::Path) -> Option<MsxFile> {
    let name = path.file_name()?.to_string_lossy();
    let name = name.trim_end_matches(".gz");
    let base = std::path::Path::new(name).file_stem()?.to_string_lossy();
    let dir = path.parent()?;
    ["msx", "MSX"].iter().find_map(|ext| {
        let p = dir.join(format!("{base}.{ext}"));
        let bytes = std::fs::read(&p).ok()?;
        let name = p.file_name()?.to_string_lossy().into_owned();
        Some(MsxFile::new(&name, &crate::io::decode_text(&bytes)))
    })
}

/// Saves the project's MSX file beside its INP file (`project.msx`), as
/// part of saving the project. Returns the file name written.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_beside(app: &mut EpanetApp, inp: &std::path::Path) -> Result<Option<String>, String> {
    let Some(m) = &mut app.net.msx else {
        return Ok(None);
    };
    let path = inp.with_extension("msx");
    std::fs::write(&path, &m.text).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    m.name = name.clone();
    Ok(Some(name))
}

/// Takes in an MSX file chosen with Open.
pub fn poll(app: &mut EpanetApp) {
    for item in app.msx.inbox.drain() {
        match item {
            Ok((name, bytes)) if app.msx.work.is_some() => {
                // Load in the editor: into its working copy
                app.msx.work = Some(MsxFile::new(&name, &crate::io::decode_text(&bytes)));
                app.msx.draft = None;
                app.msx.edit = None;
            }
            Ok((name, bytes)) => take_file(app, &name, &bytes),
            Err(e) => app.status = format!("Could not open the MSX file: {e}"),
        }
    }
    // EPANET's own quality is not computed while EPANET-MSX runs
    if app.msx_active() {
        use crate::style::{LinkTheme, NodeTheme};
        if app.prefs.node_theme == NodeTheme::Quality {
            app.prefs.node_theme = NodeTheme::None;
        }
        if app.prefs.link_theme == LinkTheme::Quality {
            app.prefs.link_theme = LinkTheme::None;
        }
    } else {
        // and its species are not shown while it does not run
        use crate::style::{LinkTheme, NodeTheme};
        if matches!(app.prefs.node_theme, NodeTheme::Msx(_)) {
            app.prefs.node_theme = NodeTheme::None;
        }
        if matches!(app.prefs.link_theme, LinkTheme::Msx(_)) {
            app.prefs.link_theme = LinkTheme::None;
        }
    }
}

/// The file name of a model made in the editor: that of the project.
fn own_name(app: &EpanetApp) -> String {
    format!("{}.msx", app.file_name)
}

/// Whether the model in the editor has species, so that it can run.
fn has_model(app: &EpanetApp) -> bool {
    let file = app.msx.work.as_ref().or(app.net.msx.as_ref());
    file.is_some_and(|w| !w.model().species.is_empty())
}

/// Whether EPANET-MSX runs with the analyses, and the switch for it (which
/// needs a model).
fn status_bar(app: &mut EpanetApp, ui: &mut Ui) {
    use crate::i18n::tr;
    let has_model = has_model(app);
    let mut on = app.msx.enabled && has_model;
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Multi-Species Analysis")).font(crate::fonts::bold(14.0)));
        ui.add_space(8.0);
        let text = if on { tr("Enabled") } else { tr("Disabled") };
        let resp = ui
            .add_enabled_ui(has_model, |ui| crate::widgets::switch(ui, &mut on, text))
            .inner
            .on_disabled_hover_text(tr("Choose a reaction model first"));
        if resp.changed() {
            app.msx.enabled = on;
            app.mark_results_stale();
        }
    });
    let note = tr("Use EPANET-MSX for water-quality analysis.");
    ui.add(egui::Label::new(RichText::new(note).weak()).truncate());
}

/// Makes an MSX file that was read (opened, or dropped on the window) the
/// project's.
pub fn take_file(app: &mut EpanetApp, name: &str, bytes: &[u8]) {
    let file = MsxFile::new(name, &crate::io::decode_text(bytes));
    let n = file.model().species.len();
    app.status = if n == 0 {
        format!("{name} declares no species — check its [SPECIES] section")
    } else {
        format!("Loaded EPANET-MSX file {name} ({n} species) — run an analysis")
    };
    set_file(app, Some(file));
}

/// Opens the arsenic oxidation/adsorption example of the EPANET-MSX manual:
/// its network, with its MSX file.
#[cfg(test)]
pub fn open_example(app: &mut EpanetApp) {
    use eui_core::msx::examples;
    app.msx.pending = Some(MsxFile::new("example.msx", examples::MSX));
    app.load_document("MSX Example.inp", examples::INP, None);
}

// ----- results ------------------------------------------------------------

/// The species the results hold for nodes (bulk species only, as wall
/// species live on pipe walls) or for links, as indices into the species.
pub fn result_species(res: Option<&SimResults>, nodes: bool) -> Vec<usize> {
    let Some(m) = res.and_then(|r| r.msx.as_ref()) else {
        return Vec::new();
    };
    (0..m.species().len())
        .filter(|&s| !nodes || !m.species()[s].wall)
        .collect()
}

/// The species ID and concentration units of species `s`.
pub fn species_label(res: Option<&SimResults>, s: usize) -> Option<(String, String)> {
    let m = res?.msx.as_ref()?;
    Some((m.species().get(s)?.id.clone(), m.units(s)))
}

/// A species theme's name: the species ID.
pub fn theme_name(app: &EpanetApp, s: usize) -> Option<String> {
    species_label(app.results.as_ref(), s).map(|l| l.0)
}

/// The value a species theme shows for result row `r` at the map's time.
pub fn theme_value(app: &EpanetApp, nodes: bool, s: usize, r: usize) -> Option<f32> {
    let m = app.results.as_ref()?.msx.as_ref()?;
    if nodes {
        m.node(app.period, s, r)
    } else {
        m.link(app.period, s, r)
    }
}

/// Legend intervals for species `s`: four equal steps from 0 to the largest
/// value of any period (rounded), so that colors keep their meaning while
/// the map is animated.
pub fn default_breaks(res: Option<&SimResults>, s: usize, nodes: bool) -> Option<[f32; 4]> {
    let m = res?.msx.as_ref()?;
    let (lo, hi) = if nodes {
        m.node_range(s)?
    } else {
        m.link_range(s)?
    };
    let lo = lo.min(0.0);
    let span = hi - lo;
    if span.is_nan() || span <= 0.0 {
        return None;
    }
    let step = nice(span / 5.0);
    Some([1.0, 2.0, 3.0, 4.0].map(|k| lo + k * step))
}

/// Rounds a positive step to 1, 2 or 5 times a power of ten.
fn nice(x: f32) -> f32 {
    let p = 10f32.powf(x.log10().floor());
    let m = x / p;
    p * if m < 1.5 {
        1.0
    } else if m < 3.5 {
        2.0
    } else if m < 7.5 {
        5.0
    } else {
        10.0
    }
}

// ----- dialog -------------------------------------------------------------

/// Opens the MSX Editor on a working copy of the project's MSX file (an
/// empty one if it has none).
pub fn open_editor(app: &mut EpanetApp) {
    if app.net.msx.is_none() {
        // turned on for a model that was not saved
        app.msx.enabled = false;
    }
    app.msx.work = Some(
        app.net
            .msx
            .clone()
            .unwrap_or_else(|| MsxFile::new(&own_name(app), "[TITLE]\n\n")),
    );
    app.msx.hub_text = None;
    app.msx.draft = None;
    app.msx.row = None;
    app.msx.edit = None;
    if app.msx.page == Page::Hub {
        app.msx.page = Page::General;
    }
    app.msx_catalog.from_start = true;
    app.dialog = crate::app::Dialog::Msx;
}

/// Puts a WaterMSXHub model in the editor's working copy and shows it there;
/// nothing if the editor was closed while it was downloaded.
pub fn load_in_editor(app: &mut EpanetApp, name: &str, bytes: &[u8]) {
    if app.dialog != crate::app::Dialog::Msx || app.msx.work.is_none() {
        return;
    }
    let file = MsxFile::new(name, &crate::io::decode_text(bytes));
    app.msx.hub_text = Some(file.text.clone());
    app.msx.work = Some(file);
    app.msx.draft = None;
    app.msx.row = None;
    app.msx.edit = None;
    app.msx.page = Page::General;
}

/// Whether the editor holds changes of the user that are not saved (a model
/// just loaded from WaterMSXHub is not one).
pub fn editor_changed(app: &EpanetApp) -> bool {
    let m = &app.msx;
    let Some(w) = &m.work else { return false };
    let saved = match &app.net.msx {
        Some(f) => w.text == f.text,
        None => w.text.trim() == "[TITLE]",
    };
    m.edit.is_some() || !(saved || m.hub_text.as_ref() == Some(&w.text))
}

/// Closes the editor without saving.
pub fn drop_editor(app: &mut EpanetApp) {
    app.msx.work = None;
    app.msx.draft = None;
    app.msx.edit = None;
}

/// The page of a section.
fn section(name: &str) -> Page {
    let k = SECTIONS.iter().position(|s| s.name == name);
    k.map_or(Page::General, Page::Section)
}

/// The name of a page in the editor's list.
fn page_title(page: Page) -> &'static str {
    crate::i18n::tr(match page {
        Page::General | Page::Hub => "Overview",
        Page::Title => "Title",
        Page::Section(k) => match SECTIONS[k].name {
            "OPTIONS" => "Options",
            "SPECIES" => "Species",
            "COEFFICIENTS" => "Coefficients",
            "TERMS" => "Terms",
            "PIPES" => "Pipes",
            "TANKS" => "Tanks",
            "DIFFUSIVITY" => "Diffusivity",
            "QUALITY" => "Initial Quality",
            "SOURCES" => "Sources",
            "PARAMETERS" => "Parameters",
            "PATTERNS" => "Patterns",
            "REPORT" => "Report",
            name => name,
        },
    })
}

/// The pages of the editor, in groups.
fn pages() -> [(&'static str, Vec<Page>); 4] {
    let sections = |names: &[&str]| names.iter().map(|n| section(n)).collect::<Vec<_>>();
    let mut model = vec![Page::General, Page::Title];
    model.extend(sections(&[
        "SPECIES",
        "COEFFICIENTS",
        "PARAMETERS",
        "TERMS",
    ]));
    [
        ("Model", model),
        ("Reactions", sections(&["PIPES", "TANKS"])),
        ("Conditions", sections(&["QUALITY", "SOURCES", "PATTERNS"])),
        ("Settings", sections(&["OPTIONS", "DIFFUSIVITY", "REPORT"])),
    ]
}

/// EPANET-UI's MSX Editor: whether EPANET-MSX runs at the top, the sections
/// of the file in groups on the left, the selected one's table (with a toolbar
/// and a hint) on the right, and Help, Cancel, Save and Save and Close below.
/// Edits go to a working copy until they are saved. The page grows with the
/// window.
pub fn dialog(app: &mut EpanetApp, ui: &mut Ui) -> bool {
    poll(app);
    if app.msx.work.is_none() {
        open_editor(app);
    }
    let ctx = ui.ctx().clone();
    let width = ui.available_width().max(810.0);
    ui.set_width(width);
    status_bar(app, ui);
    ui.add_space(6.0);
    // what the window leaves above the buttons
    let buttons = 8.0 + 26.0 + 2.0 * ui.spacing().item_spacing.y;
    let height = (ui.available_height() - buttons).max(370.0);
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.set_height(height);
            // the list of pages
            ui.vertical(|ui| {
                ui.set_width(150.0);
                // all pages fit in the height of the editor
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.spacing_mut().button_padding.y = 0.0;
                // the WaterMSXHub page opens from the Overview
                let shown = match app.msx.page {
                    Page::Hub => Page::General,
                    page => page,
                };
                // the text is applied or cancelled first
                let editing = app.msx.edit.is_some();
                ui.add_enabled_ui(!editing, |ui| {
                    for (g, (group, pages)) in pages().into_iter().enumerate() {
                        if g > 0 {
                            ui.add_space(4.0);
                        }
                        let group = RichText::new(crate::i18n::tr(group)).size(11.0).weak();
                        ui.add(egui::Label::new(group).truncate());
                        for page in pages {
                            let button = egui::Button::selectable(
                                shown == page && !editing,
                                page_title(page),
                            );
                            if ui.add(button.min_size(egui::vec2(150.0, 19.0))).clicked() {
                                app.msx.page = page;
                                app.msx.row = None;
                            }
                        }
                    }
                });
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.set_height(height);
                match app.msx.page {
                    _ if app.msx.edit.is_some() => text_editor(app, ui),
                    Page::General => general_page(app, ui),
                    Page::Hub => crate::msx_catalog::models(app, ui),
                    Page::Title => title_page(app, ui),
                    Page::Section(k) if SECTIONS[k].name == "OPTIONS" => options_page(app, ui, k),
                    Page::Section(k) if SECTIONS[k].name == "REPORT" => report_page(app, ui, k),
                    Page::Section(k) => section_page(app, ui, k),
                }
            });
        },
    );
    ui.add_space(8.0);
    let mut close = false;
    ui.horizontal(|ui| {
        let b = |ui: &mut Ui, t: &str| ui.add_sized([96.0, 26.0], egui::Button::new(t)).clicked();
        // as wide as the list of pages
        if ui
            .add_sized([150.0, 26.0], egui::Button::new("Help"))
            .clicked()
        {
            crate::help::open(&ctx, "Multi-Species Quality");
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let save = primary(crate::i18n::tr("Save and Close"));
            if ui.add_sized([110.0, 26.0], save).clicked() {
                save_model(app);
                drop_editor(app);
                close = true;
            }
            if b(ui, "Save") {
                save_model(app);
            }
            if b(ui, "Cancel") {
                drop_editor(app);
                close = true;
            }
        });
    });
    close
}

/// Makes the working copy the project's MSX file (as an edit, for undo),
/// and on the desktop writes it beside the project's file.
fn save_model(app: &mut EpanetApp) {
    apply_text(app);
    let Some(w) = app.msx.work.clone() else {
        return;
    };
    let empty = w.model().species.is_empty() && w.text.trim() == "[TITLE]";
    let new = (!empty).then_some(w);
    if new != app.net.msx {
        let on = app.msx.enabled;
        set_file(app, new);
        app.msx.enabled = on && app.net.msx.is_some();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = app.path.clone()
            && let Ok(Some(name)) = save_beside(app, &path)
        {
            app.status = format!("Saved {name}");
            // it took the name of the project's file
            app.msx.work.clone_from(&app.net.msx);
        }
    }
    if app.net.msx.is_some() && !app.msx.enabled {
        app.status =
            crate::i18n::tr("The MSX model is saved, but EPANET-MSX is off: turn it on to use it")
                .into();
    }
}

/// The yellow hint at the bottom of a page: the section's name in the file,
/// and what to enter.
fn hint(ui: &mut Ui, section: &str, text: &str) {
    let bg = if ui.visuals().dark_mode {
        egui::Color32::from_rgb(0x3a, 0x38, 0x2a)
    } else {
        crate::style::HINT_BG
    };
    egui::Frame::NONE
        .fill(bg)
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(190)))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(36.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("[{section}]")).strong());
                ui.label(text);
            });
        });
}

/// Asks for an MSX file, to edit.
fn load(app: &EpanetApp, ctx: &egui::Context) {
    crate::io::open_file(&app.msx.inbox, ctx, "EPANET-MSX file", &["msx", "MSX"]);
}

/// Whether something is in the editor (a new file has only `[TITLE]`).
fn written(app: &EpanetApp) -> bool {
    let file = app.msx.work.as_ref();
    file.is_some_and(|w| !matches!(w.text.trim(), "" | "[TITLE]"))
}

/// The Overview page: the ways to a model, or the one in the editor.
fn general_page(app: &mut EpanetApp, ui: &mut Ui) {
    if written(app) {
        model_page(app, ui);
    } else {
        start_page(app, ui);
    }
}

/// The ways to a model: the ready ones in a list, a file, or one's own.
fn start_page(app: &mut EpanetApp, ui: &mut Ui) {
    use crate::i18n::tr;
    button_row(ui, |ui| {
        ui.label(RichText::new(tr("Choose a reaction model")).font(crate::fonts::bold(18.0)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button(tr("Create from Template…"))
                .on_hover_text(tr("A single species, chlorine, decaying in the water"))
                .clicked()
            {
                app.msx.work = Some(MsxFile::new(&own_name(app), TEMPLATE));
                app.msx.draft = None;
            }
            if ui.button(tr("Open MSX File…")).clicked() {
                load(app, ui.ctx());
            }
        });
    });
    let about = tr("Pick a ready one, open a file, or enter your own in the pages on the left.");
    ui.add(egui::Label::new(RichText::new(about).weak()).truncate());
    ui.add_space(6.0);
    crate::msx_catalog::models(app, ui);
}

/// The model in the editor: its title and file, its species, what Validate
/// Model found, and what to do next.
fn model_page(app: &mut EpanetApp, ui: &mut Ui) {
    use crate::i18n::{tr, trf};
    let Some(file) = app.msx.work.clone() else {
        return;
    };
    let model = file.model();
    let saved = app.net.msx.as_ref() == Some(&file);
    let ctx = ui.ctx().clone();
    // of the text as it is now
    let found = app
        .msx
        .checked
        .clone()
        .filter(|(text, _)| *text == file.text);
    // what the texts and the buttons leave to the species and the problems
    let room = (ui.available_height() - 160.0).max(200.0);
    let species_height = if found.is_some() { room * 0.4 } else { room };

    let title = if model.title.is_empty() {
        RichText::new(tr("Untitled model")).weak()
    } else {
        RichText::new(&model.title)
    };
    ui.add(egui::Label::new(title.font(crate::fonts::bold(18.0))).truncate())
        .on_hover_text(&model.title);
    button_row(ui, |ui| {
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width() - 270.0);
            ui.add(egui::Label::new(&file.name).truncate())
                .on_hover_text(&file.name);
        });
        if ui.button(tr("Save As…")).clicked()
            && let Err(e) = crate::io::save_report(&file.text, &file.name, &ctx)
        {
            app.status = format!("Could not save the MSX file: {e}");
        }
        ui.add_space(4.0);
        if saved {
            ui.label(RichText::new(tr("Saved")).weak());
        } else {
            ui.label(RichText::new(tr("Unsaved changes")).color(note_color(ui)));
        }
    });
    ui.add_space(4.0);
    table_frame(ui).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("msx_species")
            .max_height(species_height)
            .min_scrolled_height(species_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = (ui.available_width() - 40.0) / 3.0;
                egui::Grid::new("msx_species_grid")
                    .num_columns(3)
                    .striped(true)
                    .spacing([8.0, 3.0])
                    .min_col_width(width)
                    .show(ui, |ui| {
                        for h in ["Species", "Type", "Units"] {
                            ui.horizontal(|ui| {
                                ui.add_space(6.0);
                                ui.label(RichText::new(tr(h)).strong());
                            });
                        }
                        ui.end_row();
                        for (k, s) in model.species.iter().enumerate() {
                            let place = if s.wall {
                                tr("On pipe walls")
                            } else {
                                tr("In the water")
                            };
                            for text in [s.id.as_str(), place, &model.units(k)] {
                                ui.horizontal(|ui| {
                                    ui.add_space(6.0);
                                    ui.label(text);
                                });
                            }
                            ui.end_row();
                        }
                    });
            });
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.button(tr("Validate Model")).clicked() {
            let issues = eui_core::msx_check::check(&file, &app.net);
            app.msx.checked = Some((file.text.clone(), issues));
        }
        if ui.button(tr("Edit as Text…")).clicked() {
            app.msx.edit = Some(file.text.clone());
        }
    });
    if let Some((_, issues)) = &found {
        ui.add_space(2.0);
        let errors = issues.iter().filter(|i| i.error).count();
        let (color, text) = if errors == 0 {
            let green = if ui.visuals().dark_mode {
                egui::Color32::from_rgb(0x6c, 0xd0, 0x8c)
            } else {
                egui::Color32::from_rgb(0x1b, 0x7f, 0x3b)
            };
            (green, tr("✔ No errors were found.").to_string())
        } else {
            (
                ui.visuals().error_fg_color,
                trf("Errors to correct: {}", &[&errors]),
            )
        };
        let missing = |i: &MsxIssue| i.not_in_network();
        button_row(ui, |ui| {
            ui.label(RichText::new(text).color(color).strong());
            if !issues.iter().any(missing) {
                return;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if issues.iter().any(|i| i.section == "REPORT" && missing(i))
                    && ui
                        .button(tr("Report All Nodes and Links"))
                        .on_hover_text(tr(
                            "Reports all, in place of the IDs that this network does not have",
                        ))
                        .clicked()
                    && let Some(work) = &mut app.msx.work
                {
                    eui_core::msx_check::report_all(work, &app.net);
                    let issues = eui_core::msx_check::check(work, &app.net);
                    app.msx.checked = Some((work.text.clone(), issues));
                    app.msx.draft = None;
                }
                let note = tr("The model may be written for another network.");
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(note).truncate())
                        .on_hover_text(note);
                });
            });
        });
        let mut open = None;
        egui::ScrollArea::vertical()
            .id_salt("msx_issues")
            .max_height(room * 0.6 - 34.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for i in issues {
                    ui.horizontal(|ui| {
                        let values: Vec<&dyn std::fmt::Display> =
                            i.values.iter().map(|v| v as _).collect();
                        let text = RichText::new(trf(i.text, &values));
                        let text = if i.error {
                            text
                        } else {
                            text.color(note_color(ui))
                        };
                        let page = section(i.section);
                        let link = trf("Open {}", &[&page_title(page)]);
                        ui.scope(|ui| {
                            ui.set_max_width(ui.available_width() - 190.0);
                            ui.add(egui::Label::new(text.clone()).truncate())
                                .on_hover_text(text);
                        });
                        if ui.link(link).clicked() {
                            open = Some(page);
                        }
                    });
                }
            });
        if let Some(page) = open {
            app.msx.page = page;
            app.msx.row = None;
        }
    }
    ui.add_space(4.0);
    ui.label(if app.msx.enabled && saved {
        tr("Close the editor and run Analyze from the main window.")
    } else if app.msx.enabled {
        tr("Save your model, then run Analyze from the main window.")
    } else {
        tr("Enable Multi-Species Analysis and save, then run Analyze from the main window.")
    });
    ui.add_space(4.0);
    button_row(ui, |ui| {
        ui.label(RichText::new(tr("Another model:")).weak());
        if ui.button(tr("Browse Models…")).clicked() {
            app.msx.page = Page::Hub;
        }
        if ui.button(tr("Open MSX File…")).clicked() {
            load(app, &ctx);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button(tr("Clear Model"))
                .on_hover_text(tr(
                    "Empties the editor; the project keeps its model until you save",
                ))
                .clicked()
            {
                app.msx.work = Some(MsxFile::new(&own_name(app), "[TITLE]\n\n"));
                app.msx.draft = None;
                app.msx.row = None;
            }
        });
    });
}

/// A row of texts and buttons, the texts centered on the buttons.
fn button_row(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 26.0;
        ui.horizontal(contents);
    });
}

/// The color of what needs a look but is not an error.
fn note_color(ui: &Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(0xf0, 0xb0, 0x60)
    } else {
        egui::Color32::from_rgb(0x9a, 0x58, 0x00)
    }
}

/// The button of the main action of a page.
fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(egui::Color32::WHITE)).fill(crate::widgets::ACCENT)
}

/// The key of the title's draft (it has no table).
const TITLE_DRAFT: usize = usize::MAX;

/// The page of the model's title.
fn title_page(app: &mut EpanetApp, ui: &mut Ui) {
    let Some(work) = &mut app.msx.work else {
        return;
    };
    // what is typed, with its spaces
    if app.msx.draft.as_ref().is_none_or(|d| d.0 != TITLE_DRAFT) {
        app.msx.draft = Some((TITLE_DRAFT, vec![vec![work.model().title]]));
    }
    let (_, rows) = app.msx.draft.as_mut().expect("the draft");
    let edit = egui::TextEdit::singleline(&mut rows[0][0]).desired_width(f32::INFINITY);
    if ui.add(edit).changed() {
        work.set_title(&rows[0][0]);
    }
    ui.add_space(4.0);
    hint(
        ui,
        "TITLE",
        crate::i18n::tr("Enter a title for the model, in one line."),
    );
}

/// What each page is for (its hint).
fn section_note(name: &str) -> &'static str {
    match name {
        "OPTIONS" => {
            "Set the options to change: an empty one keeps its default. TIMESTEP is in \
             seconds, SEGMENTS is the most segments of a pipe, and PECLET limits dispersion."
        }
        "SPECIES" => {
            "Enter each specie: BULK in the water or WALL on pipe walls, its name, \
             mass units (MG, UG, MOLE, MMOL) and tolerances (empty: ATOL and RTOL of Options)."
        }
        "COEFFICIENTS" => {
            "Enter each reaction coefficient and its value: a CONSTANT has it everywhere, a \
             PARAMETER can have another in single pipes or tanks (in Parameters)."
        }
        "TERMS" => "Enter intermediate expressions, used by name in the reactions.",
        "PIPES" => "Enter a pipe reaction expression for each specie.",
        "TANKS" => "Enter a tank reaction expression for each bulk specie.",
        "DIFFUSIVITY" => {
            "Enter the molecular diffusivity of bulk species relative to chlorine (1 is as chlorine), for dispersion."
        }
        "QUALITY" => {
            "Enter initial concentrations: GLOBAL for every node and pipe, NODE or \
             LINK for one (also in their Property Editor)."
        }
        "SOURCES" => {
            "Enter sources at nodes: CONCEN, MASS, SETPOINT or FLOWPACED, a strength \
             and an optional pattern (also in a node's Property Editor)."
        }
        "PARAMETERS" => {
            "Enter the pipes and tanks where a coefficient has another value. It must be of \
             type PARAMETER in Coefficients."
        }
        "PATTERNS" => "Enter multipliers for each pattern time step (a pattern may span rows).",
        "REPORT" => {
            "Choose the species, nodes and links whose results are written to the Status \
             Report. Decimals are those of a species' values."
        }
        _ => "",
    }
}

/// A flat toolbar button: an icon with a tooltip, framed under the pointer.
fn tool(ui: &mut Ui, enabled: bool, icon: Icon, tip: &str) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(30.0, 28.0), egui::Sense::click());
        let style = ui.style().interact(&resp);
        if resp.hovered() {
            ui.painter().rect(
                rect,
                4.0,
                style.weak_bg_fill,
                style.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        crate::icons::paint(ui.painter(), icon, rect.center(), 16.0, style.text_color());
        resp.on_hover_text(crate::i18n::tr(tip)).clicked()
    })
    .inner
}

/// The height of the cells of a table, typed in or chosen from a list.
const CELL: f32 = 24.0;

/// A cell to type in, as high as the drop-down lists beside it.
fn cell_edit(text: &mut String, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text)
        .desired_width(width)
        .min_size(egui::vec2(0.0, CELL))
        .vertical_align(egui::Align::Center)
}

/// The header of a table's column, over the text of its cells.
fn header(ui: &mut Ui, text: &str, width: f32) {
    ui.horizontal(|ui| {
        ui.set_min_width(width);
        ui.add_space(6.0);
        ui.label(RichText::new(text).strong());
    });
}

/// What a column of a section's table can hold, to choose from; empty for a
/// column that is typed in.
fn column_choices(section: &str, column: &str, model: &MsxModel) -> Vec<String> {
    match (section, column) {
        // sources and diffusivity are of species in the water
        ("SOURCES" | "DIFFUSIVITY", "Species") => model
            .species
            .iter()
            .filter(|s| !s.wall)
            .map(|s| s.id.clone())
            .collect(),
        (_, "Species") => model.species.iter().map(|s| s.id.clone()).collect(),
        (_, "Parameter") => model.parameters().map(|p| p.id.clone()).collect(),
        // a source may have no pattern
        (_, "Pattern") if !model.patterns.is_empty() => std::iter::once(String::new())
            .chain(model.patterns.iter().cloned())
            .collect(),
        ("SPECIES", "Units") => ["MG", "UG", "MOLE", "MMOL"].map(String::from).to_vec(),
        _ => Vec::new(),
    }
}

/// A row for node `id` in the Sources or the Initial Quality table, with its
/// strength or value left to enter.
fn node_row(section: &str, id: &str, model: &MsxModel) -> Option<Vec<String>> {
    let species = model.species.iter().find(|s| !s.wall)?.id.clone();
    let (kind, columns) = match section {
        // works at any node, unlike a concentration source
        "SOURCES" => ("SETPOINT", 5),
        "QUALITY" => ("NODE", 4),
        _ => return None,
    };
    let mut row = vec![kind.to_string(), id.to_string(), species];
    row.resize(columns + 1, String::new());
    Some(row)
}

/// The options of EPANET-MSX: their names, defaults and, for some, the values
/// to choose from.
const OPTIONS: [(&str, &str, &[&str]); 9] = [
    ("AREA_UNITS", "FT2", &["FT2", "M2", "CM2"]),
    ("RATE_UNITS", "DAY", &["SEC", "MIN", "HR", "DAY"]),
    ("SOLVER", "EUL", &["EUL", "RK5", "ROS2"]),
    ("COUPLING", "NONE", &["NONE", "FULL"]),
    ("TIMESTEP", "300", &[]),
    ("ATOL", "0.01", &[]),
    ("RTOL", "0.001", &[]),
    ("SEGMENTS", "5000", &[]),
    ("PECLET", "1000", &[]),
];

/// A row for every option, empty if the file does not set it (of one set twice
/// the last, which the engine uses); then what else the section has.
fn option_rows(mut rows: Vec<Vec<String>>) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for (name, ..) in OPTIONS {
        let mut row = vec![name.to_string(), String::new(), String::new()];
        rows.retain(|r| {
            let same = r[0].eq_ignore_ascii_case(name);
            if same {
                row[1..].clone_from_slice(&r[1..]);
            }
            !same
        });
        out.push(row);
    }
    out.extend(rows);
    out
}

/// The absolute and the relative tolerance of species without their own.
fn default_tolerances(file: &MsxFile) -> [String; 2] {
    let options = SECTIONS.iter().find(|s| s.name == "OPTIONS");
    let rows = option_rows(options.map(|s| file.rows(s)).unwrap_or_default());
    ["ATOL", "RTOL"].map(|name| {
        let k = OPTIONS.iter().position(|o| o.0 == name).unwrap_or(0);
        match rows[k][1].as_str() {
            "" => OPTIONS[k].1.to_string(),
            v => v.to_string(),
        }
    })
}

/// A drop-down list for `cell`, which is empty for the default. Returns
/// whether it was changed.
fn choice(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    width: f32,
    cell: &mut String,
    default: &str,
    list: &[&str],
) -> bool {
    let shown = if cell.is_empty() {
        RichText::new(default).weak()
    } else {
        RichText::new(&*cell)
    };
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(width)
        .show_ui(ui, |ui| {
            if ui.selectable_label(cell.is_empty(), default).clicked() {
                cell.clear();
                changed = true;
            }
            for v in list {
                if ui
                    .selectable_label(cell.eq_ignore_ascii_case(v), *v)
                    .clicked()
                {
                    *cell = v.to_string();
                    changed = true;
                }
            }
        });
    changed
}

/// The Options page: every option on its own row, set or at its default.
fn options_page(app: &mut EpanetApp, ui: &mut Ui, k: usize) {
    use crate::i18n::trf;
    let s = &SECTIONS[k];
    let Some(work) = &mut app.msx.work else {
        return;
    };
    if app.msx.draft.as_ref().is_none_or(|d| d.0 != k) {
        app.msx.draft = Some((k, option_rows(work.rows(s))));
    }
    let (_, rows) = app.msx.draft.as_mut().expect("the draft");
    let height = (ui.available_height() - 86.0).max(284.0);
    let comment = ui.available_width() - 100.0 - 160.0 - 40.0;
    let mut changed = false;
    table_frame(ui).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("msx_options")
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = CELL;
                egui::Grid::new("msx_options_grid")
                    .num_columns(3)
                    .striped(true)
                    .spacing([8.0, 3.0])
                    .show(ui, |ui| {
                        for (h, w) in [("Option", 100.0), ("Value", 160.0), ("Comment", comment)] {
                            header(ui, h, w);
                        }
                        ui.end_row();
                        for (r, row) in rows.iter_mut().enumerate() {
                            let option = OPTIONS.get(r);
                            let default =
                                option.map_or(String::new(), |o| trf("{} (default)", &[&o.1]));
                            ui.horizontal(|ui| {
                                ui.add_space(6.0);
                                ui.label(&row[0]);
                            });
                            let cell = &mut row[1];
                            if let Some((_, _, list)) = option.filter(|o| !o.2.is_empty()) {
                                changed |=
                                    choice(ui, ("msx_option", r), 160.0, cell, &default, list);
                            } else {
                                changed |=
                                    ui.add(cell_edit(cell, 160.0).hint_text(default)).changed();
                            }
                            changed |= ui.add(cell_edit(&mut row[2], comment)).changed();
                            ui.end_row();
                        }
                    });
            });
    });
    if changed {
        // an option without a value is left out of the file
        let set: Vec<Vec<String>> = rows
            .iter()
            .filter(|r| !r[1].trim().is_empty())
            .map(|r| vec![r[0].clone(), eui_core::num::normalize(&r[1]), r[2].clone()])
            .collect();
        work.set_rows(s, &set);
    }
    ui.add_space(6.0);
    hint(ui, s.name, section_note(s.name));
}

/// The choice of the Report page for the nodes or links listed beside it.
const LISTED: &str = "IDs";

/// The Report page's rows: the nodes, the links, every species and the page
/// size, then what else the section has. Their cells are the item, what is
/// reported (empty for the default), the IDs or the number, and the comment.
fn report_rows(file: Vec<Vec<String>>, model: &MsxModel) -> Vec<Vec<String>> {
    let row = |item: &str| {
        vec![
            item.to_string(),
            String::new(),
            String::new(),
            String::new(),
        ]
    };
    let mut out = vec![row("NODES"), row("LINKS")];
    out.extend(model.species.iter().map(|s| row(&s.id)));
    out.push(row("PAGESIZE"));
    let size = out.len() - 1;
    for r in file {
        let key = r[0].to_ascii_uppercase();
        let values: Vec<&str> = r[1].split_whitespace().collect();
        let first = values.first().copied().unwrap_or_default();
        let at = if key.starts_with("NODE") {
            Some(0)
        } else if key.starts_with("LINK") {
            Some(1)
        } else if key.starts_with("SPECIE") {
            model
                .species
                .iter()
                .position(|s| s.id.eq_ignore_ascii_case(first))
                .map(|m| m + 2)
        } else if key == "PAGESIZE" {
            Some(size)
        } else {
            None
        };
        let Some(at) = at else {
            out.push(vec![
                r[0].clone(),
                String::new(),
                r[1].clone(),
                r[2].clone(),
            ]);
            continue;
        };
        let item = &mut out[at];
        if at < 2 {
            // lines of IDs add up, until an ALL or a NONE
            match first.to_ascii_uppercase().as_str() {
                "ALL" => (item[1], item[2]) = ("ALL".into(), String::new()),
                "NONE" => (item[1], item[2]) = (String::new(), String::new()),
                _ if item[1] == "ALL" => {}
                _ => {
                    item[1] = LISTED.into();
                    item[2] = format!("{} {}", item[2], values.join(" ")).trim().into();
                }
            }
        } else if at == size {
            item[2] = first.into();
        } else {
            if let Some(show) = values.get(1) {
                let yes = show.eq_ignore_ascii_case("YES");
                item[1] = if yes { "YES".into() } else { String::new() };
            }
            if let Some(decimals) = values.get(2) {
                item[2] = decimals.to_string();
            }
        }
        if !r[2].is_empty() {
            item[3].clone_from(&r[2]);
        }
    }
    out
}

/// The section's lines for the rows of the Report page; what is not reported
/// is left out.
fn report_lines(rows: &[Vec<String>], species: usize) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for (k, r) in rows.iter().enumerate() {
        let (item, show, detail) = (&r[0], r[1].as_str(), r[2].trim());
        let mut line = |key: &str, values: String| {
            out.push(vec![key.to_string(), values, r[3].clone()]);
        };
        if k < 2 {
            if show == LISTED {
                let ids: Vec<&str> = detail
                    .split(|c: char| c.is_whitespace() || c == ',')
                    .filter(|t| !t.is_empty())
                    .collect();
                // EPANET-MSX reads at most 40 items of a line
                for part in ids.chunks(20) {
                    line(item, part.join(" "));
                }
            } else if !show.is_empty() {
                line(item, show.to_string());
            }
        } else if k < species + 2 {
            if !show.is_empty() {
                line("SPECIES", format!("{item} {show} {detail}").trim().into());
            }
        } else if !detail.is_empty() {
            line(item, detail.to_string());
        }
    }
    out
}

/// The Report page: what of the results is written to the Status Report.
fn report_page(app: &mut EpanetApp, ui: &mut Ui, k: usize) {
    use crate::i18n::{tr, trf};
    let s = &SECTIONS[k];
    let Some(work) = &mut app.msx.work else {
        return;
    };
    let model = work.model();
    let species = model.species.len();
    if app.msx.draft.as_ref().is_none_or(|d| d.0 != k) {
        app.msx.draft = Some((k, report_rows(work.rows(s), &model)));
    }
    let (_, rows) = app.msx.draft.as_mut().expect("the draft");
    let height = (ui.available_height() - 86.0).max(284.0);
    let (item_width, show_width, comment) = (110.0, 120.0, 150.0);
    let detail = ui.available_width() - item_width - show_width - comment - 48.0;
    let mut changed = false;
    table_frame(ui).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("msx_report")
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = CELL;
                egui::Grid::new("msx_report_grid")
                    .num_columns(4)
                    .striped(true)
                    .spacing([8.0, 3.0])
                    .show(ui, |ui| {
                        for (h, w) in [
                            ("Item", item_width),
                            ("Report", show_width),
                            ("IDs or Decimals", detail),
                            ("Comment", comment),
                        ] {
                            header(ui, h, w);
                        }
                        ui.end_row();
                        for (r, row) in rows.iter_mut().enumerate() {
                            let is_species = (2..species + 2).contains(&r);
                            ui.horizontal(|ui| {
                                ui.set_max_width(item_width);
                                ui.add_space(6.0);
                                ui.add(egui::Label::new(&row[0]).truncate());
                            });
                            if r < species + 2 {
                                let (default, list): (&str, &[&str]) = if is_species {
                                    ("NO", &["YES"])
                                } else {
                                    ("NONE", &["ALL", LISTED])
                                };
                                let id = ("msx_report", r);
                                changed |= choice(ui, id, show_width, &mut row[1], default, list);
                            } else {
                                ui.label("");
                            }
                            // IDs only for a list, decimals only for a species reported
                            let (on, empty) = if is_species {
                                (!row[1].is_empty(), trf("{} (default)", &[&2]))
                            } else if r < 2 {
                                (row[1] == LISTED, tr("IDs, with spaces between").to_string())
                            } else if r == species + 2 {
                                // the page size: no pages
                                (true, trf("{} (default)", &[&0]))
                            } else {
                                (true, String::new())
                            };
                            if on {
                                changed |= ui
                                    .add(cell_edit(&mut row[2], detail).hint_text(empty))
                                    .changed();
                            } else {
                                ui.label("");
                            }
                            changed |= ui.add(cell_edit(&mut row[3], comment)).changed();
                            ui.end_row();
                        }
                    });
            });
    });
    if changed {
        work.set_rows(s, &report_lines(rows, species));
    }
    ui.add_space(6.0);
    hint(ui, s.name, section_note(s.name));
}

/// The frame around a page's table.
fn table_frame(ui: &Ui) -> egui::Frame {
    egui::Frame::NONE
        .fill(if ui.visuals().dark_mode {
            ui.visuals().extreme_bg_color
        } else {
            egui::Color32::WHITE
        })
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(160)))
}

/// A section of the MSX file as an editable table, the comment last.
fn section_page(app: &mut EpanetApp, ui: &mut Ui, k: usize) {
    let s = &SECTIONS[k];
    let Some(work) = &app.msx.work else {
        return;
    };
    if app.msx.draft.as_ref().is_none_or(|d| d.0 != k) {
        app.msx.draft = Some((k, work.rows(s)));
        app.msx.row = None;
    }
    let n = s.columns.len();
    // the table takes what the toolbar and the hint leave of the page
    let table_height = (ui.available_height() - 130.0).max(240.0);
    let mut changed = false;
    let model = work.model();
    let choices: Vec<Vec<String>> = s
        .columns
        .iter()
        .map(|c| column_choices(s.name, c, &model))
        .collect();
    // what an empty tolerance of a species stands for
    let tolerances = (s.name == "SPECIES").then(|| default_tolerances(work));
    // the node selected on the map can be added with a click
    let node = match app.selection {
        Some(eui_core::props::Element::Node(i)) => Some(app.net.nodes[i].id.clone()),
        _ => None,
    };
    let node_row = node.and_then(|id| node_row(s.name, &id, &model));
    let (_, rows) = app.msx.draft.as_mut().expect("the draft");
    let sel = app.msx.row.filter(|r| *r < rows.len());
    // EPANET-UI's toolbar: insert, move, delete, cut, copy, paste
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if crate::icons::icon_button(ui, Icon::Add, "Add Row").clicked() {
            let at = sel.map_or(rows.len(), |r| r + 1);
            rows.insert(at, vec![String::new(); n + 1]);
            app.msx.row = Some(at);
        }
        ui.separator();
        if tool(
            ui,
            sel.is_some_and(|r| r > 0),
            Icon::MoveUp,
            "Move the row up",
        ) && let Some(r) = sel
        {
            rows.swap(r, r - 1);
            app.msx.row = Some(r - 1);
            changed = true;
        }
        if tool(
            ui,
            sel.is_some_and(|r| r + 1 < rows.len()),
            Icon::MoveDown,
            "Move the row down",
        ) && let Some(r) = sel
        {
            rows.swap(r, r + 1);
            app.msx.row = Some(r + 1);
            changed = true;
        }
        if tool(ui, sel.is_some(), Icon::Trash, "Delete the row")
            && let Some(r) = sel
        {
            rows.remove(r);
            app.msx.row = None;
            changed = true;
        }
        ui.separator();
        if tool(ui, sel.is_some(), Icon::Cut, "Cut the row")
            && let Some(r) = sel
        {
            app.msx.clip = Some(rows.remove(r));
            changed = true;
        }
        if tool(ui, sel.is_some(), Icon::Copy, "Copy the row")
            && let Some(r) = sel
        {
            app.msx.clip = Some(rows[r].clone());
        }
        if tool(ui, app.msx.clip.is_some(), Icon::Paste, "Paste the row")
            && let Some(c) = app.msx.clip.clone()
        {
            let at = sel.map_or(rows.len(), |r| r + 1);
            rows.insert(at, c);
            app.msx.row = Some(at);
            changed = true;
        }
        if let Some(row) = node_row {
            ui.separator();
            if ui
                .button(crate::i18n::trf("Add Node {}", &[&row[1]]))
                .on_hover_text(crate::i18n::tr(
                    "Adds a row for the node selected on the map",
                ))
                .clicked()
            {
                app.msx.row = Some(rows.len());
                rows.push(row);
            }
        }
    });
    let mut widths: Vec<f32> = (0..=n)
        .map(|c| {
            if c == n {
                150.0 // comment
            } else if s.rest && c + 1 == n {
                200.0
            } else if c == 0 && !s.keywords.is_empty() {
                100.0
            } else {
                90.0
            }
        })
        .collect();
    // the width left goes to the expressions, or to all columns
    let taken = widths.iter().sum::<f32>() + 4.0 * n as f32 + 28.0;
    let extra = (ui.available_width() - taken).max(0.0);
    if s.rest {
        widths[n - 1] += extra;
    } else {
        for w in &mut widths {
            *w += extra / (n + 1) as f32;
        }
    }
    table_frame(ui).inner_margin(4.0).show(ui, |ui| {
        egui::ScrollArea::both()
            .id_salt(("msx_section", k))
            .max_height(table_height)
            .min_scrolled_height(table_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = CELL;
                egui::Grid::new(("msx_grid", k))
                    .num_columns(n + 1)
                    .striped(true)
                    .spacing([4.0, 3.0])
                    .show(ui, |ui| {
                        for (c, h) in s.columns.iter().chain(["Comment"].iter()).enumerate() {
                            header(ui, h, widths[c]);
                        }
                        ui.end_row();
                        for (r, row) in rows.iter_mut().enumerate() {
                            row.resize(n + 1, String::new());
                            for c in 0..=n {
                                let cell = &mut row[c];
                                if c == 0 && !s.keywords.is_empty() {
                                    let shown = if cell.is_empty() {
                                        "…".to_string()
                                    } else {
                                        cell.to_ascii_uppercase()
                                    };
                                    let resp = egui::ComboBox::from_id_salt(("msx_kw", k, r))
                                        .selected_text(shown)
                                        .width(widths[c])
                                        .show_ui(ui, |ui| {
                                            for kw in s.keywords {
                                                let on = cell.eq_ignore_ascii_case(kw);
                                                if ui.selectable_label(on, *kw).clicked() {
                                                    *cell = kw.to_string();
                                                    changed = true;
                                                }
                                            }
                                        });
                                    if resp.response.clicked() {
                                        app.msx.row = Some(r);
                                    }
                                    continue;
                                }
                                let list = choices.get(c).filter(|l| !l.is_empty());
                                if let Some(list) = list {
                                    let shown = if cell.is_empty() { "…" } else { &**cell };
                                    let resp = egui::ComboBox::from_id_salt(("msx_list", k, r, c))
                                        .selected_text(shown.to_string())
                                        .width(widths[c])
                                        .show_ui(ui, |ui| {
                                            for v in list {
                                                let on = cell.eq_ignore_ascii_case(v);
                                                let name = if v.is_empty() { "(none)" } else { v };
                                                if ui.selectable_label(on, name).clicked() {
                                                    cell.clone_from(v);
                                                    changed = true;
                                                }
                                            }
                                        });
                                    if resp.response.clicked() {
                                        app.msx.row = Some(r);
                                    }
                                    continue;
                                }
                                let mut edit = cell_edit(cell, widths[c]);
                                if let Some(t) = &tolerances
                                    && (3..5).contains(&c)
                                {
                                    edit = edit.hint_text(t[c - 3].as_str());
                                }
                                let resp = ui.add(edit);
                                if resp.gained_focus() {
                                    app.msx.row = Some(r);
                                }
                                if resp.changed() {
                                    changed = true;
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
    });
    if changed {
        // numbers typed with a decimal comma go in the file with a point
        let rows: Vec<Vec<String>> = rows
            .iter()
            .map(|r| {
                r.iter()
                    .enumerate()
                    .map(|(k, c)| {
                        if k < n {
                            eui_core::num::normalize(c)
                        } else {
                            c.clone()
                        }
                    })
                    .collect()
            })
            .collect();
        if let Some(w) = &mut app.msx.work {
            w.set_rows(s, &rows);
        }
    }
    ui.add_space(6.0);
    hint(ui, s.name, section_note(s.name));
}

/// Puts the text being edited, if any, in the working copy.
fn apply_text(app: &mut EpanetApp) {
    if let Some(text) = app.msx.edit.take() {
        if let Some(w) = &mut app.msx.work {
            w.text = text;
        }
        app.msx.draft = None;
    }
}

/// The MSX file's text, edited in the place of the page; Apply puts it in
/// the working copy.
fn text_editor(app: &mut EpanetApp, ui: &mut Ui) {
    let mut apply = false;
    let mut cancel = false;
    if let Some(text) = &mut app.msx.edit {
        let height = (ui.available_height() - 34.0).max(290.0);
        egui::ScrollArea::vertical()
            .id_salt("msx_text")
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(text)
                        .font(egui::TextStyle::Monospace)
                        .code_editor()
                        .min_size(egui::vec2(0.0, height))
                        .desired_width(f32::INFINITY),
                );
            });
        ui.horizontal(|ui| {
            let species = MsxModel::parse(text).species.len();
            ui.label(RichText::new(format!("{species} species")).weak());
            apply = ui.button(crate::i18n::tr("Apply")).clicked();
            cancel = ui.button(crate::i18n::tr("Cancel")).clicked();
        });
    }
    if apply {
        apply_text(app);
    } else if cancel {
        app.msx.edit = None;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::style::{LinkTheme, NodeTheme};

    pub(crate) fn new_app() -> (egui::Context, EpanetApp) {
        let ctx = egui::Context::default();
        let app = EpanetApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        (ctx, app)
    }

    pub(crate) fn finish_run(app: &mut EpanetApp) {
        let start = std::time::Instant::now();
        while app.run.is_some() {
            assert!(
                start.elapsed().as_secs() < 60,
                "the analysis did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.poll_simulation();
        }
        app.refresh_maps();
    }

    /// The EPANET-MSX example, analyzed.
    pub(crate) fn example_app_with_results() -> (egui::Context, EpanetApp) {
        let (ctx, mut app) = new_app();
        open_example(&mut app);
        app.run_simulation(&ctx);
        finish_run(&mut app);
        (ctx, app)
    }

    /// The dialogs as drawn: their pieces of text.
    fn texts(app: &mut EpanetApp, ctx: &egui::Context) -> Vec<String> {
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 900.0),
            )),
            ..Default::default()
        };
        let mut texts = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(input(), |ui| crate::dialogs::show(app, ui.ctx()));
            out.textures_delta.clear();
            texts = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                    _ => None,
                })
                .collect();
        }
        texts
    }

    #[test]
    fn nice_steps() {
        assert_eq!(nice(0.27), 0.2);
        assert_eq!(nice(4.0), 5.0);
        assert_eq!(nice(8.0), 10.0);
        assert_eq!(nice(0.011), 0.01);
    }

    #[test]
    fn the_template_declares_a_species() {
        let m = MsxModel::parse(TEMPLATE);
        assert_eq!(m.species.len(), 1);
        assert_eq!(m.units(0), "MG/L");
    }

    #[test]
    fn the_example_runs_and_its_species_are_map_themes() {
        let (_ctx, mut app) = example_app_with_results();
        assert_eq!(app.net.nodes.len(), 5);
        assert!(app.msx.enabled);
        assert_eq!(app.net.msx.as_ref().unwrap().name, "example.msx");
        let m = app.results.as_ref().unwrap().msx.as_ref().unwrap();
        assert_eq!(m.species().len(), 5);
        // bulk species at nodes, all species in links
        let nodes = app.node_themes();
        assert!(nodes.contains(&NodeTheme::Msx(2)) && !nodes.contains(&NodeTheme::Msx(3)));
        assert!(app.link_themes().contains(&LinkTheme::Msx(3)));
        app.prefs.node_theme = NodeTheme::Msx(2);
        assert_eq!(app.prefs.node_theme, NodeTheme::Msx(2));
        assert_eq!(app.node_theme_name(app.prefs.node_theme), "AStot");
        assert_eq!(app.node_theme_units(app.prefs.node_theme), "UG/L");
        let n = app.results.as_ref().unwrap().n_periods;
        app.period = n - 1;
        let c = app.net.node_index("C").unwrap();
        let v = app.node_theme_value(c).unwrap();
        assert!(v > 1.0 && v < 10.5, "AStot at C: {v}");
        // the legend covers the values of every period
        let b = app.node_legend().breaks;
        assert!(
            b.windows(2).all(|w| w[0] < w[1]) && b[3] <= 10.0 && b[3] >= 6.0,
            "{b:?}"
        );
        app.prefs.link_theme = LinkTheme::Msx(3);
        assert_eq!(app.link_theme_units(app.prefs.link_theme), "UG/M2");
        assert!(
            app.link_theme_value(app.net.link_index("5").unwrap())
                .unwrap()
                > 0.0
        );
        // turning EPANET-MSX off makes the results out of date
        assert!(!app.results_stale());
        app.msx.enabled = false;
        app.mark_results_stale();
        assert!(app.results_stale());
        // ... and its species are no longer themes: None, not "MSX Species"
        poll(&mut app);
        assert_eq!(app.prefs.node_theme, NodeTheme::None);
        assert_eq!(app.prefs.link_theme, LinkTheme::None);
        assert!(
            !app.node_themes()
                .iter()
                .any(|t| matches!(t, NodeTheme::Msx(_)))
        );
        app.msx.enabled = true;
        assert!(app.node_themes().contains(&NodeTheme::Msx(2)));
        app.msx.enabled = false;
        // another network has no MSX file: the species themes go
        app.load_example("Net1", eui_core::examples::NET1);
        assert!(app.net.msx.is_none());
        assert!(!matches!(app.prefs.node_theme, NodeTheme::Msx(_)));
        assert!(!matches!(app.prefs.link_theme, LinkTheme::Msx(_)));
    }

    #[test]
    fn plugins_read_the_species() {
        let (_ctx, mut app) = example_app_with_results();
        let src = r#"
            let s = msx_species();
            message(`${s.len()} ${s[4]}`);
            message(`${node_species("Source", "NH2CL", 0)}`);
            message(`${link_species("5", "AS5s", periods() - 1) > 0.0}`);
        "#;
        let out = crate::scripting::run_source(&mut app, "t", src, None).unwrap();
        assert!(
            out.contains("5 NH2CL") && out.contains("2.5") && out.contains("true"),
            "{out}"
        );
        let wall = r#"node_species("C", "AS5s", 0)"#;
        let e = crate::scripting::run_source(&mut app, "t", wall, None).unwrap_err();
        assert!(e.contains("wall species"), "{e}");
    }

    #[test]
    fn the_editor_shows_the_model_like_epanet_ui() {
        let (ctx, mut app) = new_app();
        open_editor(&mut app);
        let t = texts(&mut app, &ctx);
        // the pages, the ways to a model and the buttons
        for s in [
            "Overview",
            "Title",
            "Options",
            "Species",
            "Pipes",
            "Tanks",
            "Terms",
            "Coefficients",
            "Parameters",
            "Initial Quality",
            "Sources",
            "Patterns",
            "Diffusivity",
            "Report",
            "Choose a reaction model",
            "Load in the editor",
            "Open MSX File…",
            "Create from Template…",
            "Help",
            "Cancel",
            "Save",
            "Save and Close",
            "Disabled",
        ] {
            assert!(t.iter().any(|x| x == s), "{s} missing from {t:?}");
        }
        open_example(&mut app);
        open_editor(&mut app);
        let t = texts(&mut app, &ctx);
        let has = |t: &[String], s: &str| t.iter().any(|x| x == s);
        for s in [
            "Enabled",
            "Arsenic Oxidation/Adsorption Example",
            "example.msx",
            "Saved",
            "AStot",
            "UG/M2",
            "On pipe walls",
            "Validate Model",
            "Edit as Text…",
            "Save As…",
            "Clear Model",
            "Close the editor and run Analyze from the main window.",
        ] {
            assert!(has(&t, s), "{s} missing from {t:?}");
        }
        assert!(!has(&t, "Choose a reaction model"));
        app.msx.enabled = false;
        let t = texts(&mut app, &ctx);
        assert!(has(&t, "Disabled") && !has(&t, "Enabled"), "{t:?}");
        app.msx.enabled = true;
        // edited as text, the text takes the place of the page
        app.msx.edit = Some("[TITLE]".into());
        let t = texts(&mut app, &ctx);
        assert!(has(&t, "Apply") && !has(&t, "Validate Model"));
        app.msx.edit = None;
        let page =
            |name: &str| Page::Section(SECTIONS.iter().position(|s| s.name == name).unwrap());
        app.msx.page = page("PIPES");
        let t = texts(&mut app, &ctx);
        for s in [
            "Type",
            "Species",
            "Expression",
            "Comment",
            "-Ka*AS3*NH2CL",
            "Arsenite oxidation",
            "EQUIL",
            "Enter a pipe reaction expression for each specie.",
        ] {
            assert!(t.iter().any(|x| x == s), "{s} missing from {t:?}");
        }
        app.msx.page = page("QUALITY");
        let t = texts(&mut app, &ctx);
        for s in ["NODE", "Source", "NH2CL", "2.5"] {
            assert!(t.iter().any(|x| x == s), "{s} missing from {t:?}");
        }
        // results are not part of the editor: they are on the map and in the reports
        assert!(!t.iter().any(|x| x == "Results"), "{t:?}");
    }

    /// Species, parameters and patterns are chosen from the model's own, and
    /// the node selected on the map gets a row with a click.
    #[test]
    fn tables_offer_the_models_names_and_the_selected_node() {
        let (ctx, mut app) = new_app();
        open_example(&mut app);
        let model = app.net.msx.as_ref().unwrap().model();
        let list = |section, column| column_choices(section, column, &model);
        assert_eq!(list("PIPES", "Species").len(), 5);
        assert_eq!(list("SOURCES", "Species"), ["AS3", "AS5", "AStot", "NH2CL"]);
        assert!(list("SOURCES", "Pattern").is_empty());
        assert!(list("SOURCES", "Strength").is_empty());
        open_editor(&mut app);
        let page =
            |name: &str| Page::Section(SECTIONS.iter().position(|s| s.name == name).unwrap());
        app.msx.page = page("SOURCES");
        let has = |t: &[String]| t.iter().any(|x| x == "Add Node C");
        assert!(!has(&texts(&mut app, &ctx)));
        let i = app.net.node_index("C").unwrap();
        app.select(Some(eui_core::props::Element::Node(i)));
        assert!(has(&texts(&mut app, &ctx)));
        app.msx.page = page("PIPES");
        assert!(!has(&texts(&mut app, &ctx)));
        assert_eq!(
            node_row("SOURCES", "C", &model).unwrap(),
            ["SETPOINT", "C", "AS3", "", "", ""]
        );
        assert_eq!(
            node_row("QUALITY", "C", &model).unwrap(),
            ["NODE", "C", "AS3", "", ""]
        );
    }

    /// The Options page has a row for every option, and writes the ones set.
    #[test]
    fn every_option_has_one_row() {
        let s = &SECTIONS[0];
        let names: Vec<&str> = OPTIONS.iter().map(|o| o.0).collect();
        assert_eq!((s.name, names.as_slice()), ("OPTIONS", s.keywords));
        let file = MsxFile::new(
            "a.msx",
            "[TITLE]\n\n[OPTIONS]\n solver EUL\n SOLVER RK5 ;fast\n COMPILER NONE\n",
        );
        let rows = option_rows(file.rows(s));
        assert_eq!(rows.len(), OPTIONS.len() + 1);
        assert_eq!(rows[2], ["SOLVER", "RK5", "fast"]);
        assert_eq!(rows[0], ["AREA_UNITS", "", ""]);
        assert_eq!(rows.last().unwrap()[0], "COMPILER");
        assert_eq!(default_tolerances(&file), ["0.01", "0.001"]);
        let file2 = MsxFile::new("b.msx", "[OPTIONS]\n ATOL 0.5\n");
        assert_eq!(default_tolerances(&file2), ["0.5", "0.001"]);

        let (ctx, mut app) = new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        open_editor(&mut app);
        app.msx.work = Some(file);
        app.msx.page = Page::Section(0);
        let before = app.msx.work.clone();
        let t = texts(&mut app, &ctx);
        for (name, ..) in OPTIONS {
            assert_eq!(t.iter().filter(|x| *x == name).count(), 1, "{name} {t:?}");
        }
        for x in ["FT2 (default)", "300 (default)", "RK5"] {
            assert!(t.iter().any(|y| y == x), "{x} {t:?}");
        }
        // looking at the page changes nothing
        assert_eq!(app.msx.work, before);
    }

    /// The Report page has a row for the nodes, the links and every species,
    /// and writes what is reported.
    #[test]
    fn the_report_is_chosen_by_item() {
        let k = SECTIONS.iter().position(|s| s.name == "REPORT").unwrap();
        let s = &SECTIONS[k];
        let (ctx, mut app) = new_app();
        open_example(&mut app);
        open_editor(&mut app);
        let mut file = app.msx.work.clone().unwrap();
        let model = file.model();
        let rows = report_rows(file.rows(s), &model);
        let items: Vec<&str> = rows.iter().map(|r| r[0].as_str()).collect();
        assert_eq!(
            items,
            [
                "NODES", "LINKS", "AS3", "AS5", "AStot", "AS5s", "NH2CL", "PAGESIZE"
            ]
        );
        assert_eq!(rows[0][1..3], ["IDs", "C D"]);
        assert_eq!((rows[2][1].as_str(), rows[3][1].as_str()), ("", "YES"));
        // written and read again, it is the same
        file.set_rows(s, &report_lines(&rows, 5));
        assert_eq!(report_rows(file.rows(s), &model), rows);

        // lines of IDs add up, a FILE is kept, a long list takes more lines
        let line = |k: &str, v: &str| vec![k.to_string(), v.to_string(), String::new()];
        let lines = vec![line("NODE", "A"), line("NODES", "B"), line("FILE", "a.rpt")];
        let mut rows = report_rows(lines, &model);
        assert_eq!(rows[0][1..3], ["IDs", "A B"]);
        rows[0][2] = "n, ".repeat(45);
        rows[1][1] = "ALL".into();
        rows[2][1] = "YES".into();
        rows[2][2] = "4".into();
        let out = report_lines(&rows, 5);
        assert_eq!(out.iter().filter(|l| l[0] == "NODES").count(), 3);
        for l in [
            line("LINKS", "ALL"),
            line("SPECIES", "AS3 YES 4"),
            line("FILE", "a.rpt"),
        ] {
            assert!(out.contains(&l), "{l:?} {out:?}");
        }

        // looking at the page changes nothing
        let before = app.msx.work.clone();
        app.msx.page = Page::Section(k);
        let t = texts(&mut app, &ctx);
        assert!(t.iter().any(|x| x == "AStot") && t.iter().any(|x| x == "YES"));
        assert_eq!(app.msx.work, before);
    }

    /// The size the open dialog is drawn at.
    pub(crate) fn dialog_size(app: &mut EpanetApp, ctx: &egui::Context) -> egui::Vec2 {
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 2400.0),
            )),
            ..Default::default()
        };
        let mut size = egui::Vec2::ZERO;
        for _ in 0..3 {
            let mut out = ctx.run_ui(input(), |ui| crate::dialogs::show(app, ui.ctx()));
            out.textures_delta.clear();
            let r = out
                .shapes
                .iter()
                .map(|c| c.shape.visual_bounding_rect().intersect(c.clip_rect))
                .filter(|r| r.is_finite())
                .fold(egui::Rect::NOTHING, |a, b| a.union(b));
            size = r.size();
        }
        size
    }

    /// The title is typed on its own page, spaces included.
    #[test]
    fn the_title_is_edited() {
        let (ctx, mut app) = new_app();
        open_example(&mut app);
        open_editor(&mut app);
        app.msx.page = Page::Title;
        let frame = |app: &mut EpanetApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1500.0, 1000.0),
                )),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| crate::dialogs::show(app, ui.ctx()));
            out.textures_delta.clear();
            out.shapes
        };
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(&mut app, vec![]);
        }
        let field = shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == app.msx.work.as_ref()?.model().title => {
                    Some(c.shape.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("the title");
        let pos = field.center();
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut app, vec![egui::Event::PointerMoved(pos), press(true)]);
        frame(&mut app, vec![press(false)]);
        let end = egui::Event::Key {
            key: egui::Key::End,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(&mut app, vec![end]);
        for text in [" ", "two"] {
            frame(&mut app, vec![egui::Event::Text(text.into())]);
        }
        let title = app.msx.work.as_ref().unwrap().model().title;
        assert_eq!(title, "Arsenic Oxidation/Adsorption Example two");
    }

    /// What was found is shown with a way to its page, until the model changes.
    #[test]
    fn the_problems_of_the_model_are_listed() {
        let (ctx, mut app) = new_app();
        open_example(&mut app);
        open_editor(&mut app);
        let check = |app: &mut EpanetApp| {
            let file = app.msx.work.clone().unwrap();
            let issues = eui_core::msx_check::check(&file, &app.net);
            app.msx.checked = Some((file.text, issues));
        };
        let has = |t: &[String], s: &str| t.iter().any(|x| x == s);
        check(&mut app);
        let t = texts(&mut app, &ctx);
        assert!(has(&t, "✔ No errors were found."), "{t:?}");
        assert!(has(&t, "No initial value, starting from 0: AS5"), "{t:?}");
        assert!(has(&t, "Open Initial Quality"), "{t:?}");
        let work = app.msx.work.as_mut().unwrap();
        work.text = work.text.replace("-Ka*AS3*NH2CL", "-Kx*AS3*NH2CL");
        assert!(!has(&texts(&mut app, &ctx), "✔ No errors were found."));
        check(&mut app);
        let t = texts(&mut app, &ctx);
        assert!(!has(&t, "✔ No errors were found."), "{t:?}");
        assert!(has(&t, "Open Pipes") && has(&t, "Unsaved changes"), "{t:?}");
    }

    /// The editor keeps EPANET-UI's size, whatever the page.
    #[test]
    fn the_editor_has_a_fixed_size() {
        let (ctx, mut app) = new_app();
        open_example(&mut app);
        open_editor(&mut app);
        let mut sizes = Vec::new();
        let all = pages().into_iter().flat_map(|g| g.1);
        for page in all.chain([Page::Hub]) {
            app.msx.page = page;
            sizes.push(dialog_size(&mut app, &ctx));
        }
        app.msx.page = Page::General;
        app.msx.edit = Some(TEMPLATE.into());
        sizes.push(dialog_size(&mut app, &ctx));
        app.msx.edit = None;
        // with many problems, and without a model
        let file = MsxFile::new(
            "a.msx",
            &[TEMPLATE, &" MASS x y z\n A B C\n".repeat(9)].concat(),
        );
        let mut issues = eui_core::msx_check::check(&file, &app.net);
        issues.extend(issues.clone());
        issues.extend(issues.clone());
        app.msx.checked = Some((file.text.clone(), issues));
        app.msx.work = Some(file);
        sizes.push(dialog_size(&mut app, &ctx));
        app.msx.work = Some(MsxFile::new("a.msx", "[TITLE]\n\n"));
        sizes.push(dialog_size(&mut app, &ctx));
        for s in &sizes {
            assert!(s.x < 920.0 && s.y < 580.0, "{sizes:?}");
            assert!((s.y - sizes[0].y).abs() < 2.0, "{sizes:?}");
        }
    }

    /// In a larger window the page fills it, with the buttons at the bottom.
    #[test]
    fn the_editor_fills_a_maximized_window() {
        let (ctx, mut app) = new_app();
        open_example(&mut app);
        open_editor(&mut app);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1500.0, 1000.0));
        let frames = |app: &mut EpanetApp| {
            let mut shapes = Vec::new();
            for _ in 0..4 {
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| crate::dialogs::show(app, ui.ctx()));
                out.textures_delta.clear();
                shapes = out.shapes;
            }
            shapes
        };
        frames(&mut app);
        let id = egui::Id::new((
            "dialog_maximized",
            "Multi-Species Quality Editor (EPANET-MSX 2.0)",
        ));
        ctx.data_mut(|d| d.insert_temp(id, true));
        let mut cases: Vec<(Page, bool)> = pages()
            .into_iter()
            .flat_map(|g| g.1)
            .map(|p| (p, false))
            .collect();
        cases.extend([(Page::Hub, false), (Page::General, true)]);
        for (page, text) in cases {
            app.msx.page = page;
            app.msx.edit = text.then(|| TEMPLATE.to_string());
            let shapes = frames(&mut app);
            let at = |name: &str| {
                shapes
                    .iter()
                    .filter_map(|c| match &c.shape {
                        egui::Shape::Text(t) if t.galley.text() == name => {
                            Some(c.shape.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .max_by(|a, b| a.bottom().total_cmp(&b.bottom()))
                    .unwrap_or_else(|| panic!("no {name} on {page:?}"))
            };
            for (name, left) in [("Help", 0.0), ("Save and Close", 1300.0)] {
                let r = at(name);
                assert!(
                    r.top() > 930.0 && r.bottom() < 985.0,
                    "{page:?} {name} {r:?}"
                );
                assert!(
                    r.left() > left && r.right() < 1480.0,
                    "{page:?} {name} {r:?}"
                );
            }
            if let Page::Section(k) = page {
                // the hint is under the table, the comments are the last column
                let hint = at(section_note(SECTIONS[k].name));
                assert!(hint.top() > 850.0, "{page:?} {hint:?}");
                let comment = at("Comment");
                assert!(
                    comment.left() > 480.0 && comment.right() < 1480.0,
                    "{page:?} {comment:?}"
                );
            }
        }
    }

    /// Edits go to a working copy: Cancel drops them, Save and Close makes
    /// them the project's (undo takes them back).
    #[test]
    fn the_editor_saves_or_cancels_its_working_copy() {
        let (_ctx, mut app) = new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        open_editor(&mut app);
        app.msx.work.as_mut().unwrap().text = TEMPLATE.into();
        app.msx.work = None; // Cancel
        assert!(app.net.msx.is_none());
        open_editor(&mut app);
        app.msx.work.as_mut().unwrap().text = TEMPLATE.into();
        // it runs only if it was turned on
        save_model(&mut app);
        drop_editor(&mut app);
        assert_eq!(app.net.msx.as_ref().unwrap().model().species[0].id, "CL2");
        assert!(!app.msx_active());
        app.undo();
        open_editor(&mut app);
        app.msx.work.as_mut().unwrap().text = TEMPLATE.into();
        app.msx.enabled = true;
        save_model(&mut app);
        drop_editor(&mut app);
        assert!(app.msx_active());
        app.undo();
        // a text not yet applied is saved too
        open_editor(&mut app);
        app.msx.edit = Some(TEMPLATE.into());
        save_model(&mut app);
        drop_editor(&mut app);
        assert_eq!(app.net.msx.as_ref().unwrap().model().species[0].id, "CL2");
        app.undo();
        // turned on, then cancelled: the next model starts off
        app.msx.page = Page::Hub;
        open_editor(&mut app);
        assert_eq!(app.msx.page, Page::General);
        assert!(!app.msx.enabled);
        assert!(app.net.msx.is_none());
    }

    /// A source set on a node (as in the Property Editor) runs, and undo
    /// takes it back.
    #[test]
    fn a_source_at_a_node_feeds_the_network() {
        let (ctx, mut app) = new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        set_file(&mut app, Some(MsxFile::new("Net1.msx", TEMPLATE)));
        edit(&mut app, |m| m.set_source("9", "CL2", "SETPOINT 1.2")).unwrap();
        assert!(edit(&mut app, |m| m.set_source("9", "CL2", "BOOST 1")).is_err());
        app.run_simulation(&ctx);
        finish_run(&mut app);
        let res = app.results.as_ref().expect("results");
        let m = res.msx.as_ref().expect("MSX results");
        assert_eq!(m.species()[0].id, "CL2");
        assert_eq!(m.n_periods, res.n_periods);
        assert!(!app.report.contains("EPANET-MSX:"), "{}", app.report);
        // EPANET's own chlorine (Net1 has one) is not run beside EPANET-MSX
        assert_eq!(res.quality_flag, 0);
        let src = res.node_ids.iter().position(|id| id == "9").unwrap();
        let far = res.node_ids.iter().position(|id| id == "32").unwrap();
        let last = m.n_periods - 1;
        assert!((m.node(last, 0, src).unwrap() - 1.2).abs() < 1e-3);
        let c = m.node(last, 0, far).unwrap();
        assert!(c > 0.0 && c < 1.2, "chlorine at node 32: {c}");
        // renaming the node follows it into the MSX file
        let i = app.net.node_index("9").unwrap();
        app.checkpoint();
        assert!(app.net.rename_node(i, "R9"));
        let msx = app.net.msx.as_ref().unwrap();
        assert_eq!(msx.source("R9", "CL2").as_deref(), Some("SETPOINT 1.2"));
        // undo restores the source's node, and further back no source at all
        app.undo();
        app.undo();
        assert_eq!(app.net.msx.as_ref().unwrap().source("9", "CL2"), None);
        // removed: the next analysis has no species
        set_file(&mut app, None);
        assert!(run_input(&app).is_none());
    }
}
