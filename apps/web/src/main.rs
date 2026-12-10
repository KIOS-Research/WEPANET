//! WEPANET web app entry point. Build with `trunk build --release` in this folder.
//! `?url=<address of an .inp file>` opens that network at start.

#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast;

    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window()
            .and_then(|w| w.document())
            .expect("no document");
        let canvas = document
            .get_element_by_id("epanet_ui_canvas")
            .expect("missing canvas")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("not a canvas");
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|cc| {
                    let mut app = eui_ui::EpanetApp::new(cc);
                    // a link such as `…/?url=https://…/network.inp` opens that network
                    let query = &cc.integration_info.web_info.location.query_map;
                    if let Some(url) = query.get("url").and_then(|v| v.first()) {
                        app.open_url(url);
                    }
                    Ok(Box::new(app))
                }),
            )
            .await;
        if let Some(loading) = document.get_element_by_id("loading") {
            match result {
                Ok(()) => loading.remove(),
                Err(e) => loading
                    .set_inner_html(&format!("<p>WEPANET failed to start.</p><pre>{e:?}</pre>")),
            }
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    eprintln!("The web app is built for wasm32: run `trunk serve` in apps/web.");
}
