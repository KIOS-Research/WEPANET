//! Drafts in the browser: a tab that crashes, is killed or is discarded
//! takes its unsaved work with it, so a copy of the project (as a .wepanet
//! file) is kept in this browser while there is something to lose (by
//! `engine/drafts.js`, in IndexedDB) and offered at the next start. Saving
//! the project removes it.

use egui::RichText;

use crate::app::EpanetApp;
use crate::i18n::{tr, trf};
use crate::layers::MapLayer;

/// A draft left by another run, as listed.
pub struct Offer {
    pub id: String,
    pub name: String,
    pub when: String,
}

/// A draft read back.
pub struct Draft {
    pub id: String,
    pub name: String,
    pub project: bool,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub struct State {
    /// What the last draft holds: the document, its changes and the map layers.
    written: Option<(u64, u64, Vec<MapLayer>)>,
    /// When it was written and how long that took, in milliseconds.
    at: f64,
    cost: f64,
    /// Whether this tab has a draft stored.
    exists: bool,
    /// The drafts offered in the window.
    pub(crate) offered: Vec<Offer>,
}

/// Whether to write a draft at `now`: there is something to lose that the
/// last draft does not hold. While the page is in use, writes are spaced so
/// that a very large network takes at most about 5% of the time; leaving it
/// writes at once.
fn due(app: &EpanetApp, focused: bool, now: f64) -> bool {
    let s = &app.drafts;
    // the map layers can change without the network's generation
    let held = s
        .written
        .as_ref()
        .is_some_and(|(document, generation, layers)| {
            (*document, *generation) == (app.document_id, app.generation)
                && *layers == app.prefs.map_layers
        });
    app.unsaved() && !held && (!focused || now - s.at >= 20.0 * s.cost)
}

/// Notes the draft written at `now`, which took `cost` milliseconds.
fn wrote(app: &mut EpanetApp, now: f64, cost: f64) {
    app.drafts.written = Some((
        app.document_id,
        app.generation,
        app.prefs.map_layers.clone(),
    ));
    app.drafts.at = now;
    app.drafts.cost = cost;
    app.drafts.exists = true;
}

/// Opens a draft as the document (asking first if the open one has unsaved
/// changes).
fn recover(app: &mut EpanetApp, draft: Draft) {
    if app.pending_document.is_some() {
        app.status = "Resolve the pending project change first".into();
        return;
    }
    let before = app.document_id;
    app.pending_draft = Some((draft.id, draft.project));
    let name = format!("{}.{}", draft.name, crate::project::EXT);
    crate::project::open(app, &name, &draft.bytes, None);
    if app.document_id == before && app.pending_document.is_none() {
        // it could not be read (the status says why): nothing of it may
        // mark the next document opened
        app.pending_draft = None;
        app.pending_project = None;
        app.msx.pending = None;
    }
}

/// The network of a draft being recovered is in: it is work not saved yet,
/// and the draft is this tab's until it is.
pub fn recovered(app: &mut EpanetApp) {
    let Some((id, project)) = app.pending_draft.take() else {
        return;
    };
    app.dirty = true;
    app.project = project;
    // (what was saved of them is not known)
    app.saved_layers.clear();
    app.status = trf("Recovered {}: save it to keep it", &[&app.file_name]);
    // what it holds is stored already
    wrote(app, 0.0, 0.0);
    #[cfg(target_arch = "wasm32")]
    web::adopt(&id);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = id;
}

/// The window offering the drafts found at the start.
pub fn window(app: &mut EpanetApp, ctx: &egui::Context) {
    if app.drafts.offered.is_empty() {
        return;
    }
    // (taken before the dialog underneath sees it)
    let mut later = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let (mut recover, mut discard) = (None, None);
    egui::Modal::new(egui::Id::new("recover_drafts")).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(RichText::new(tr("Recover unsaved work?")).font(crate::fonts::bold(14.0)));
        ui.add_space(8.0);
        ui.label(tr(
            "These projects were not saved when WEPANET last closed. Drafts are kept in this browser only.",
        ));
        ui.add_space(12.0);
        egui::ScrollArea::vertical()
            .max_height(240.0)
            .show(ui, |ui| {
                for (k, offer) in app.drafts.offered.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(&offer.name);
                        ui.label(RichText::new(&offer.when).weak());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(tr("Discard")).clicked() {
                                discard = Some(k);
                            }
                            if ui.button(tr("Recover")).clicked() {
                                recover = Some(k);
                            }
                        });
                    });
                }
            });
        ui.add_space(12.0);
        later |= ui.button(tr("Not Now")).clicked();
    });
    if let Some(k) = discard {
        let offer = app.drafts.offered.remove(k);
        #[cfg(target_arch = "wasm32")]
        web::remove(&offer.id);
        #[cfg(not(target_arch = "wasm32"))]
        let _ = offer.id;
    }
    if let Some(k) = recover {
        #[cfg(target_arch = "wasm32")]
        web::take(app, &app.drafts.offered[k].id);
        #[cfg(not(target_arch = "wasm32"))]
        let _ = k;
        later = true;
    }
    if later {
        // the others stay stored, for the next start
        app.drafts.offered.clear();
    }
}

/// The browser's side.
#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::{Cell, RefCell};

    use js_sys::{Reflect, Uint8Array};
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;

    use super::{Draft, Offer, due, recover, wrote};
    use crate::app::EpanetApp;
    use crate::i18n::{tr, trf};

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(catch, js_namespace = euiDrafts, js_name = put)]
        fn js_put(
            name: &str,
            project: bool,
            bytes: &Uint8Array,
        ) -> Result<js_sys::Promise, JsValue>;
        #[wasm_bindgen(catch, js_namespace = euiDrafts, js_name = clear)]
        fn js_clear() -> Result<js_sys::Promise, JsValue>;
        #[wasm_bindgen(catch, js_namespace = euiDrafts, js_name = list)]
        fn js_list() -> Result<js_sys::Promise, JsValue>;
        #[wasm_bindgen(catch, js_namespace = euiDrafts, js_name = take)]
        fn js_take(id: &str) -> Result<js_sys::Promise, JsValue>;
        #[wasm_bindgen(catch, js_namespace = euiDrafts, js_name = adopt)]
        fn js_adopt(id: &str) -> Result<js_sys::Promise, JsValue>;
        #[wasm_bindgen(catch, js_namespace = euiDrafts, js_name = remove)]
        fn js_remove(id: &str) -> Result<js_sys::Promise, JsValue>;
        #[wasm_bindgen(catch, js_namespace = euiDrafts, js_name = discard)]
        fn js_discard() -> Result<js_sys::Promise, JsValue>;
    }

    /// What the browser answered.
    enum Answer {
        Listed(Vec<Offer>),
        Put(Result<(), String>),
        Taken(Result<Option<Draft>, String>),
    }

    thread_local! {
        /// The answers since the last frame.
        static ANSWERS: RefCell<Vec<Answer>> = const { RefCell::new(Vec::new()) };
        static ASKED: Cell<bool> = const { Cell::new(false) };
        /// Whether a draft that cannot be written has been reported.
        static TOLD: Cell<bool> = const { Cell::new(false) };
    }

    fn text(e: &JsValue) -> String {
        e.as_string()
            .or_else(|| Reflect::get(e, &"message".into()).ok()?.as_string())
            .unwrap_or_else(|| format!("{e:?}"))
    }

    fn field(v: &JsValue, name: &str) -> String {
        Reflect::get(v, &name.into())
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default()
    }

    /// Lets a promise run to its end; a failure is only logged (the draft
    /// stays, to be offered at the next start).
    fn detach(p: Result<js_sys::Promise, JsValue>) {
        wasm_bindgen_futures::spawn_local(async move {
            let done = match p {
                Ok(p) => JsFuture::from(p).await,
                Err(e) => Err(e),
            };
            if let Err(e) = done {
                log::warn!("drafts: {}", text(&e));
            }
        });
    }

    /// Queues what `p` comes to, for the next frame.
    fn answer(
        ctx: &egui::Context,
        p: Result<js_sys::Promise, JsValue>,
        read: impl FnOnce(Result<JsValue, String>) -> Answer + 'static,
    ) {
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let v = match p {
                Ok(p) => JsFuture::from(p).await,
                Err(e) => Err(e),
            };
            let a = read(v.map_err(|e| text(&e)));
            ANSWERS.with(|q| q.borrow_mut().push(a));
            ctx.request_repaint();
        });
    }

    fn failed(app: &mut EpanetApp, e: &str) {
        log::warn!("draft not written: {e}");
        if !TOLD.replace(true) {
            app.status = trf("Could not keep a draft of this project: {}", &[&e]);
        }
    }

    /// Writes the draft, when one is due.
    pub fn save(app: &mut EpanetApp) {
        let focused = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.has_focus().ok())
            .unwrap_or(false);
        let now = js_sys::Date::now();
        if !due(app, focused, now) {
            return;
        }
        let bytes = crate::project::write(app);
        // (one with a large picture is quick to make but not to store: at
        // most about 1 MB a second)
        let size = bytes.as_ref().map_or(0, Vec::len) as f64;
        wrote(app, now, (js_sys::Date::now() - now).max(size / 20_000.0));
        match bytes {
            Ok(b) => answer(
                &app.ctx,
                js_put(&app.file_name, app.project, &Uint8Array::from(&b[..])),
                |v| Answer::Put(v.map(|_| ())),
            ),
            Err(e) => failed(app, &e),
        }
    }

    /// Takes in the browser's answers, and removes the draft once there is
    /// nothing left to lose (so closing right after saving leaves none).
    pub fn poll(app: &mut EpanetApp) {
        if !ASKED.replace(true) {
            answer(&app.ctx, js_list(), |v| {
                Answer::Listed(match v {
                    Ok(v) => js_sys::Array::from(&v)
                        .iter()
                        .map(|d| Offer {
                            id: field(&d, "id"),
                            name: field(&d, "name"),
                            when: field(&d, "when"),
                        })
                        .collect(),
                    Err(e) => {
                        log::warn!("drafts not read: {e}");
                        Vec::new()
                    }
                })
            });
        }
        for a in ANSWERS.with(|q| std::mem::take(&mut *q.borrow_mut())) {
            match a {
                Answer::Listed(offered) => app.drafts.offered = offered,
                Answer::Put(Ok(())) => TOLD.set(false),
                Answer::Put(Err(e)) => failed(app, &e),
                Answer::Taken(Ok(Some(draft))) => recover(app, draft),
                Answer::Taken(Ok(None)) => {
                    app.status = tr("This draft is open in another tab").into();
                }
                Answer::Taken(Err(e)) => {
                    app.status = trf("Could not recover the draft: {}", &[&e]);
                }
            }
        }
        if app.drafts.exists && !app.unsaved() {
            app.drafts.exists = false;
            app.drafts.written = None;
            detach(js_clear());
        }
    }

    /// Reads an offered draft, to recover it.
    pub fn take(app: &EpanetApp, id: &str) {
        let owned = id.to_string();
        answer(&app.ctx, js_take(id), |v| {
            Answer::Taken(v.map(|v| {
                (!v.is_null() && !v.is_undefined()).then(|| Draft {
                    id: owned,
                    name: field(&v, "name"),
                    project: Reflect::get(&v, &"project".into()).is_ok_and(|p| p.is_truthy()),
                    bytes: Reflect::get(&v, &"bytes".into())
                        .map(|b| Uint8Array::new(&b).to_vec())
                        .unwrap_or_default(),
                })
            }))
        });
    }

    /// Makes a recovered draft this tab's own.
    pub fn adopt(id: &str) {
        detach(js_adopt(id));
    }

    /// Forgets an offered draft.
    pub fn remove(id: &str) {
        detach(js_remove(id));
    }

    /// Removes this tab's draft for good, for a reload that gives the work up.
    pub async fn discard() {
        if let Ok(p) = js_discard() {
            let _ = JsFuture::from(p).await;
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use web::{discard, poll, save};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Dialog;

    fn new_app() -> (egui::Context, EpanetApp) {
        crate::msx::tests::new_app()
    }

    fn layer(name: &str) -> MapLayer {
        MapLayer {
            name: name.into(),
            ..Default::default()
        }
    }

    /// A draft of what `app` has open, as the browser would give it back.
    fn draft(app: &EpanetApp) -> Draft {
        Draft {
            id: "1".into(),
            name: app.file_name.clone(),
            project: app.project,
            bytes: crate::project::write(app).unwrap(),
        }
    }

    /// A draft is written when there is something new to lose, without
    /// taking more than a small part of the time while the page is in use.
    #[test]
    fn a_draft_is_written_when_something_changed() {
        let (_ctx, mut app) = new_app();
        assert!(!due(&app, false, 1000.0));
        app.load_example("Net1", eui_core::examples::NET1);
        assert!(!due(&app, false, 1000.0));
        app.checkpoint();
        assert!(due(&app, true, 1000.0));
        wrote(&mut app, 1000.0, 100.0);
        assert!(!due(&app, true, 5000.0));
        assert!(!due(&app, false, 5000.0));
        app.touch();
        // 100 ms to write: not again for two seconds, unless the page is left
        assert!(!due(&app, true, 2999.0));
        assert!(due(&app, false, 1001.0));
        assert!(due(&app, true, 3000.0));
        wrote(&mut app, 3000.0, 100.0);
        // the map layers do not count as changes of the network
        app.prefs.map_layers.push(layer("Parcels"));
        assert!(due(&app, true, 9000.0));
    }

    /// A recovered draft is the work as it was, still to be saved: a plain
    /// INP document stays one, a project stays a project.
    #[test]
    fn a_recovered_draft_comes_back_unsaved() {
        for project in [false, true] {
            let (_ctx, mut a) = new_app();
            a.load_example("Net1", eui_core::examples::NET1);
            a.project = project;
            a.file_name = "Untitled".into();
            a.checkpoint();
            a.prefs.map_layers.push(layer("Parcels"));
            let d = draft(&a);

            let (_ctx, mut b) = new_app();
            recover(&mut b, d);
            // a project keeps the coordinate system its file states
            if project {
                a.net.crs = b.net.crs.clone();
            }
            assert_eq!(b.net, a.net);
            assert_eq!(b.file_name, "Untitled");
            assert_eq!(b.prefs.map_layers, a.prefs.map_layers);
            assert_eq!(b.project, project);
            assert!(b.dirty && b.unsaved() && b.saved_layers.is_empty());
            assert!(b.pending_draft.is_none());
            assert!(b.status.starts_with("Recovered Untitled"), "{}", b.status);
        }
    }

    /// Recovering does not throw away what is open without asking.
    #[test]
    fn recovering_asks_first() {
        let (_ctx, mut app) = new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        let d = draft(&app);
        app.checkpoint();
        let id = app.document_id;
        recover(&mut app, d);
        assert_eq!(app.dialog, Dialog::ConfirmReplace);
        assert!(app.pending_draft.is_some());
        app.resolve_document_change(2);
        assert!(app.pending_draft.is_none() && app.pending_project.is_none());
        assert_eq!(app.document_id, id);
    }

    /// A draft that cannot be read leaves nothing to mark the next document.
    #[test]
    fn an_unreadable_draft_leaves_nothing_behind() {
        let (_ctx, mut app) = new_app();
        app.load_example("Net1", eui_core::examples::NET1);
        let mut bad_inp = std::io::Cursor::new(Vec::new());
        {
            use std::io::Write as _;
            let mut z = zip::ZipWriter::new(&mut bad_inp);
            z.start_file("network.inp", zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(b"[PIPES]\np a\n").unwrap();
            z.finish().unwrap();
        }
        for bytes in [b"nonsense".to_vec(), bad_inp.into_inner()] {
            let id = app.document_id;
            recover(
                &mut app,
                Draft {
                    id: "1".into(),
                    name: "Town".into(),
                    project: true,
                    bytes,
                },
            );
            assert_eq!(app.document_id, id);
            assert!(app.status.starts_with("Could not"), "{}", app.status);
            assert!(app.pending_draft.is_none() && app.pending_project.is_none());
        }
        app.load_example("Net1", eui_core::examples::NET1);
        assert!(!app.dirty && !app.project);
    }

    /// The window lists what can be recovered, over the Welcome Page.
    #[test]
    fn the_drafts_are_offered() {
        let (ctx, mut app) = new_app();
        app.dialog = Dialog::Welcome;
        app.drafts.offered.push(Offer {
            id: "1".into(),
            name: "Town".into(),
            when: "2026-01-02 03:04".into(),
        });
        let mut texts = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                crate::dialogs::show(&mut app, ui.ctx())
            });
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
        for want in [
            "Recover unsaved work?",
            "Town",
            "2026-01-02 03:04",
            "Recover",
            "Discard",
            "Not Now",
        ] {
            assert!(texts.iter().any(|t| t == want), "{want}: {texts:?}");
        }
    }
}
