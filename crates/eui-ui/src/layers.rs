//! Map layers from web map services, drawn over the basemap and under the
//! network: WMS (GetMap) and ArcGIS REST map services (export). A layer is
//! asked for one picture of the area in view, in Web Mercator (or longitude/
//! latitude where a WMS has no Web Mercator), once the view has settled; the
//! picture goes through the project's coordinate transformation as the
//! basemap tiles do, so it lines up in any coordinate system, and the last
//! one stays in view while the next downloads.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Color32, Pos2, Rect, Response, RichText, Shape, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};

use crate::app::EpanetApp;
use crate::basemap::Geo;

/// The kind of service a layer comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Service {
    #[default]
    Wms,
    ArcGis,
    /// A layer of a DXF drawing, its lines kept with the layer.
    Dxf,
}

impl Service {
    fn label(self) -> &'static str {
        match self {
            Service::Wms => "WMS",
            Service::ArcGis => "ArcGIS REST map service",
            Service::Dxf => "DXF drawing",
        }
    }
}

pub use crate::dxf_layer::{LineSet, Lines};

/// A layer the user added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapLayer {
    pub name: String,
    pub service: Service,
    /// Where pictures are asked for: the WMS GetMap address or the map
    /// service's address.
    pub url: String,
    /// WMS layer names, or ArcGIS layer ids (all when empty).
    pub layers: Vec<String>,
    /// WMS version.
    pub version: String,
    /// The coordinate system pictures are asked in.
    pub crs: String,
    pub visible: bool,
    pub opacity: f32,
    /// The group it was added in, shown above it in the Map Layers panel.
    pub group: String,
    /// The form a WMS answers Identify in (GetFeatureInfo's INFO_FORMAT).
    pub info_format: String,
    /// A DXF layer's line color.
    pub color: [u8; 3],
    /// Whether a DXF layer's polygons (closed lines) are filled, in a light
    /// shade of its color.
    pub fill: bool,
    /// Whether a DXF layer's texts are shown, as labels.
    pub labels: bool,
    /// A DXF layer's lines (kept in the project file beside project.json).
    #[serde(skip)]
    pub lines: Lines,
    /// Where a WMS or ArcGIS layer has data, as the server states it: west,
    /// south, east, north in degrees.
    #[serde(default)]
    pub extent: Option<[f64; 4]>,
    /// The smallest scale it is drawn at, as a scale's denominator (an
    /// ArcGIS layer's minScale: 10000 is shown from 1:10,000 closer); 0 for
    /// any scale.
    #[serde(default)]
    pub min_scale: f64,
}

impl Default for MapLayer {
    fn default() -> Self {
        MapLayer {
            name: String::new(),
            service: Service::Wms,
            url: String::new(),
            layers: Vec::new(),
            version: "1.3.0".into(),
            crs: WEB_MERCATOR.into(),
            visible: true,
            opacity: 1.0,
            group: String::new(),
            info_format: String::new(),
            color: [0x40, 0x40, 0x40],
            fill: true,
            labels: true,
            lines: Lines::default(),
            extent: None,
            min_scale: 0.0,
        }
    }
}

/// Colors given to the layers of a DXF drawing in turn.
pub const DXF_COLORS: [[u8; 3]; 8] = [
    [0x1f, 0x77, 0xb4],
    [0xd6, 0x27, 0x28],
    [0x2c, 0xa0, 0x2c],
    [0xff, 0x7f, 0x0e],
    [0x94, 0x67, 0xbd],
    [0x8c, 0x56, 0x4b],
    [0xe3, 0x77, 0xc2],
    [0x7f, 0x7f, 0x7f],
];

const WEB_MERCATOR: &str = "EPSG:3857";
/// The Web Mercator codes a picture can be asked in.
const MERCATOR_CODES: [&str; 4] = ["EPSG:3857", "EPSG:900913", "EPSG:102100", "EPSG:102113"];
/// The coordinate systems pictures can be asked in, best first. The legacy
/// Web Mercator aliases come after longitude/latitude: some servers list
/// them but answer blank pictures (e.g. gis.ktimanet.gr with EPSG:900913),
/// while EPSG:4326 works everywhere.
const CRS_PREFERRED: [&str; 6] = [
    "EPSG:3857",
    "CRS:84",
    "EPSG:4326",
    "EPSG:900913",
    "EPSG:102100",
    "EPSG:102113",
];
/// How long the view must stay still before a new picture is asked for (s).
const SETTLE: f64 = 0.35;
/// The largest picture asked for, on either side (pixels).
const MAX_SIDE: f64 = 2048.0;
/// The URLs remembered for the Add Layer window.
const MAX_URLS: usize = 10;

fn mercator(crs: &str) -> bool {
    MERCATOR_CODES.iter().any(|c| c.eq_ignore_ascii_case(crs))
}

impl MapLayer {
    /// What tells this layer's pictures apart from another's.
    fn key(&self) -> String {
        format!(
            "{:?}|{}|{}|{}",
            self.service,
            self.url,
            self.layers.join(","),
            self.crs
        )
    }

    /// The address of a `w` x `h` picture of `b` (in the layer's coordinate
    /// system: x min, y min, x max, y max).
    /// The address that asks for the features at `xy` (in the layer's
    /// coordinate system), pixel `ij` of a `w` x `h` picture of `b`.
    fn identify_url(&self, b: [f64; 4], w: u32, h: u32, xy: [f64; 2], ij: [i64; 2]) -> String {
        match self.service {
            Service::Dxf => String::new(),
            Service::ArcGis => format!(
                "{}/identify?geometry={},{}&geometryType=esriGeometryPoint&sr=3857&layers={}\
                 &tolerance=6&mapExtent={},{},{},{}&imageDisplay={w},{h},96\
                 &returnGeometry=true&f=json",
                self.url.trim_end_matches('/'),
                xy[0],
                xy[1],
                if self.layers.is_empty() {
                    "visible".to_string()
                } else {
                    format!("visible:{}", self.layers.join(","))
                },
                b[0],
                b[1],
                b[2],
                b[3]
            ),
            Service::Wms => {
                let v13 = self.version.starts_with("1.3");
                let format = if self.info_format.is_empty() {
                    "application/json"
                } else {
                    &self.info_format
                };
                format!(
                    "{}&QUERY_LAYERS={}&INFO_FORMAT={}&FEATURE_COUNT=20&{}={}&{}={}",
                    self.image_url(b, w, h)
                        .replacen("REQUEST=GetMap", "REQUEST=GetFeatureInfo", 1),
                    encode(&self.layers.join(",")),
                    encode(format),
                    if v13 { "I" } else { "X" },
                    ij[0],
                    if v13 { "J" } else { "Y" },
                    ij[1]
                )
            }
        }
    }

    fn image_url(&self, b: [f64; 4], w: u32, h: u32) -> String {
        match self.service {
            Service::Dxf => String::new(),
            Service::ArcGis => {
                let mut u = format!(
                    "{}/export?bbox={},{},{},{}&bboxSR=3857&imageSR=3857&size={w},{h}\
                     &format=png32&transparent=true&dpi=96&f=image",
                    self.url.trim_end_matches('/'),
                    b[0],
                    b[1],
                    b[2],
                    b[3]
                );
                if !self.layers.is_empty() {
                    u += &format!("&layers=show:{}", self.layers.join(","));
                }
                u
            }
            Service::Wms => {
                let v13 = self.version.starts_with("1.3");
                // WMS 1.3.0 puts latitude first in EPSG:4326
                let bbox = if v13 && self.crs.eq_ignore_ascii_case("EPSG:4326") {
                    [b[1], b[0], b[3], b[2]]
                } else {
                    b
                };
                format!(
                    "{}SERVICE=WMS&VERSION={}&REQUEST=GetMap&LAYERS={}&STYLES=\
                     &FORMAT=image%2Fpng&TRANSPARENT=TRUE&WIDTH={w}&HEIGHT={h}&{}={}\
                     &BBOX={},{},{},{}",
                    with_query(&self.url),
                    self.version,
                    encode(&self.layers.join(",")),
                    if v13 { "CRS" } else { "SRS" },
                    encode(&self.crs),
                    bbox[0],
                    bbox[1],
                    bbox[2],
                    bbox[3]
                )
            }
        }
    }
}

/// `url` ready for more query parameters.
fn with_query(url: &str) -> String {
    if !url.contains('?') {
        format!("{url}?")
    } else if url.ends_with('?') || url.ends_with('&') {
        url.to_string()
    } else {
        format!("{url}&")
    }
}

/// Fetches `url`. In the web app an http address is asked over https first
/// (an https page may not load http). A service whose server does not allow
/// web pages to read it (no CORS), or that answers only over http, fails as
/// a network error; the request then goes through the map service proxy
/// (tools/wms-proxy, built in from `WMS_PROXY`), and so do later ones to that
/// host. The desktop app always fetches directly.
fn fetch(url: String, on_done: impl 'static + Send + FnOnce(ehttp::Result<ehttp::Response>)) {
    #[cfg(target_arch = "wasm32")]
    {
        use std::collections::HashSet;
        use std::sync::LazyLock;
        static PROXIED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
        let direct = match url.get(..7) {
            Some(scheme) if scheme.eq_ignore_ascii_case("http://") => {
                format!("https://{}", &url[7..])
            }
            _ => url.clone(),
        };
        let Some(proxy) = option_env!("WMS_PROXY").filter(|p| !p.trim().is_empty()) else {
            ehttp::fetch(ehttp::Request::get(direct), on_done);
            return;
        };
        let host = host(&url);
        let via = format!(
            "{}?url={}",
            proxy.trim().trim_end_matches('/'),
            encode(&url)
        );
        if PROXIED.lock().is_ok_and(|p| p.contains(&host)) {
            ehttp::fetch(ehttp::Request::get(via), on_done);
            return;
        }
        ehttp::fetch(ehttp::Request::get(direct), move |res| match res {
            Err(_) => {
                if let Ok(mut p) = PROXIED.lock() {
                    p.insert(host);
                }
                ehttp::fetch(ehttp::Request::get(via), on_done);
            }
            ok => on_done(ok),
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    ehttp::fetch(ehttp::Request::get(url), on_done);
}

/// Percent-encodes a query value.
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b',' => {
                out.push(b as char)
            }
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

/// `url` without the query parameters `names` (in any case).
fn without_params(url: &str, names: &[&str]) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|p| {
            let key = p.split('=').next().unwrap_or("");
            !p.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(key))
        })
        .collect();
    if kept.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", kept.join("&"))
    }
}

/// The service an address points at.
fn guess_service(url: &str) -> Option<Service> {
    let u = url.to_ascii_lowercase();
    if u.contains("/rest/services/") {
        Some(Service::ArcGis)
    } else if u.contains("service=wms") || u.contains("wmsserver") || u.contains("/wms") {
        Some(Service::Wms)
    } else {
        None
    }
}

// ----- capabilities -----------------------------------------------------------

/// What a service offers.
#[derive(Clone, Debug, Default, PartialEq)]
struct Caps {
    title: String,
    service: Service,
    /// Where pictures are asked for.
    url: String,
    version: String,
    crs: String,
    /// The form GetFeatureInfo answers in (WMS).
    info_format: String,
    layers: Vec<CapLayer>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct CapLayer {
    /// The WMS name or the ArcGIS id; empty for a WMS layer that only groups others.
    name: String,
    title: String,
    depth: usize,
    /// Shown by default.
    default: bool,
    /// Where it has data (west, south, east, north in degrees; a WMS layer
    /// without its own takes its parent's).
    extent: Option<[f64; 4]>,
    /// See [`MapLayer::min_scale`].
    min_scale: f64,
}

/// An ArcGIS map service's address, without what follows `MapServer`.
fn arcgis_base(url: &str) -> String {
    let u = url.split('?').next().unwrap_or(url).trim_end_matches('/');
    u.strip_suffix("/export").unwrap_or(u).to_string()
}

/// Where a service's description is read from.
fn caps_url(service: Service, url: &str) -> String {
    match service {
        Service::ArcGis => format!("{}?f=json", arcgis_base(url)),
        Service::Wms | Service::Dxf => format!(
            "{}SERVICE=WMS&REQUEST=GetCapabilities",
            with_query(&without_params(url, &["service", "request", "version"]))
        ),
    }
}

fn parse_arcgis(json: &str, url: &str) -> Result<Caps, String> {
    let v: serde_json::Value = serde_json::from_str(json)
        .map_err(|_| crate::i18n::tr("Not an ArcGIS map service").to_string())?;
    if let Some(e) = v.get("error") {
        return Err(e
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("The service answered with an error")
            .to_string());
    }
    let base = arcgis_base(url);
    let list = v
        .get("layers")
        .and_then(|l| l.as_array())
        .ok_or("Not an ArcGIS map service (no layers)")?;
    let parent: HashMap<i64, i64> = list
        .iter()
        .filter_map(|l| Some((l.get("id")?.as_i64()?, l.get("parentLayerId")?.as_i64()?)))
        .collect();
    let depth = |mut id: i64| {
        let mut d = 0;
        while let Some(&p) = parent.get(&id) {
            if p < 0 || d > 20 {
                break;
            }
            d += 1;
            id = p;
        }
        d
    };
    // the service's extent, for each of its layers, and the smallest scale
    // it draws at (a cached service's), for those without their own
    let extent = arcgis_extent(&v);
    let scale = |v: &serde_json::Value| {
        v.get("minScale")
            .and_then(|s| s.as_f64())
            .filter(|s| s.is_finite() && *s > 0.0)
    };
    let service_scale = scale(&v).unwrap_or(0.0);
    let layers = list
        .iter()
        .filter_map(|l| {
            let id = l.get("id")?.as_i64()?;
            Some(CapLayer {
                name: id.to_string(),
                title: l.get("name")?.as_str()?.to_string(),
                depth: depth(id),
                default: l
                    .get("defaultVisibility")
                    .and_then(|d| d.as_bool())
                    .unwrap_or(false),
                extent,
                min_scale: scale(l).unwrap_or(service_scale),
            })
        })
        .collect();
    let title = v
        .get("mapName")
        .and_then(|t| t.as_str())
        .filter(|t| !t.is_empty() && *t != "Layers")
        .map(str::to_string)
        .unwrap_or_else(|| {
            base.trim_end_matches("/MapServer")
                .rsplit('/')
                .next()
                .unwrap_or("Map service")
                .to_string()
        });
    Ok(Caps {
        title,
        service: Service::ArcGis,
        url: base,
        version: String::new(),
        crs: WEB_MERCATOR.into(),
        info_format: String::new(),
        layers,
    })
}

/// The forms GetFeatureInfo can answer in that can be read, best first.
const INFO_PREFERRED: [&str; 6] = [
    "application/json",
    "application/geo+json",
    "application/geojson",
    "application/vnd.geo+json",
    "text/plain",
    "text/html",
];

/// Parses XML that may carry a DOCTYPE: WMS 1.1 servers send
/// `<!DOCTYPE WMT_MS_Capabilities SYSTEM "…dtd">`, which roxmltree refuses
/// unless DTDs are allowed (they are never fetched).
fn parse_xml(xml: &str) -> Result<roxmltree::Document<'_>, roxmltree::Error> {
    let opt = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    roxmltree::Document::parse_with_options(xml, opt)
}

/// A WMS layer's own extent in degrees (west, south, east, north): WMS 1.3's
/// EX_GeographicBoundingBox or 1.1's LatLonBoundingBox.
fn geographic_box(layer: roxmltree::Node) -> Option<[f64; 4]> {
    fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
        n.children().find(|c| c.tag_name().name() == name)
    }
    let b = if let Some(g) = child(layer, "EX_GeographicBoundingBox") {
        let v = |name: &str| child(g, name)?.text()?.trim().parse::<f64>().ok();
        [
            v("westBoundLongitude")?,
            v("southBoundLatitude")?,
            v("eastBoundLongitude")?,
            v("northBoundLatitude")?,
        ]
    } else {
        let g = child(layer, "LatLonBoundingBox")?;
        let v = |name: &str| g.attribute(name)?.trim().parse::<f64>().ok();
        [v("minx")?, v("miny")?, v("maxx")?, v("maxy")?]
    };
    (b.iter().all(|x| x.is_finite()) && b[0] < b[2] && b[1] < b[3]).then_some(b)
}

/// An ArcGIS map service's extent in degrees (west, south, east, north),
/// from its fullExtent (or initialExtent) in the service's coordinate system.
fn arcgis_extent(v: &serde_json::Value) -> Option<[f64; 4]> {
    let e = v.get("fullExtent").or_else(|| v.get("initialExtent"))?;
    let n = |k: &str| e.get(k).and_then(|x| x.as_f64()).filter(|x| x.is_finite());
    let (x0, y0, x1, y1) = (n("xmin")?, n("ymin")?, n("xmax")?, n("ymax")?);
    let sr = e.get("spatialReference")?;
    let wkid = sr
        .get("latestWkid")
        .or_else(|| sr.get("wkid"))
        .and_then(|w| w.as_u64())?;
    // Esri's own codes of Web Mercator
    let wkid = if matches!(wkid, 102100 | 102113) {
        3857
    } else {
        wkid
    };
    let geo = Geo::parse(&format!("EPSG:{wkid}")).ok()?;
    let (mut w, mut s, mut e, mut n) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for i in 0..=4 {
        for j in 0..=4 {
            let x = x0 + (x1 - x0) * i as f64 / 4.0;
            let y = y0 + (y1 - y0) * j as f64 / 4.0;
            if let Some([lon, lat]) = geo.to_lonlat([x, y]) {
                (w, s, e, n) = (w.min(lon), s.min(lat), e.max(lon), n.max(lat));
            }
        }
    }
    (w <= e && s <= n).then(|| [w.max(-180.0), s.max(-90.0), e.min(180.0), n.min(90.0)])
}

/// `extent` (degrees) in the map's coordinates, through the project's
/// coordinate system.
fn extent_on_map(geo: &Geo, e: [f64; 4]) -> Option<[f64; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for i in 0..=4 {
        for j in 0..=4 {
            let lon = e[0] + (e[2] - e[0]) * i as f64 / 4.0;
            let lat = (e[1] + (e[3] - e[1]) * j as f64 / 4.0).clamp(-85.0, 85.0);
            if let Some([x, y]) = geo.lonlat_to([lon, lat]) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    (x0 <= x1 && y0 <= y1).then_some([x0, y0, x1, y1])
}

fn parse_wms(xml: &str, url: &str) -> Result<Caps, String> {
    let doc = parse_xml(xml).map_err(|_| "Not a WMS (no capabilities)")?;
    let root = doc.root_element();
    if !root.tag_name().name().contains("Capabilities") {
        let msg = root
            .descendants()
            .find(|n| n.tag_name().name() == "ServiceException")
            .and_then(|n| n.text())
            .map(|t| t.trim().to_string());
        return Err(msg.unwrap_or_else(|| "Not a WMS (no capabilities)".into()));
    }
    let version = root.attribute("version").unwrap_or("1.3.0").to_string();
    let child = |n: roxmltree::Node, name: &str| {
        n.children()
            .find(|c| c.tag_name().name() == name)
            .and_then(|c| c.text())
            .map(|t| t.trim().to_string())
    };
    let title = root
        .children()
        .find(|n| n.tag_name().name() == "Service")
        .and_then(|s| child(s, "Title"))
        .unwrap_or_else(|| "WMS".into());
    // where GetMap is to be asked, if the service says
    let get_map = root
        .descendants()
        .find(|n| n.tag_name().name() == "GetMap")
        .and_then(|g| {
            g.descendants()
                .filter(|n| n.tag_name().name() == "Get")
                .flat_map(|n| n.descendants())
                .find(|n| n.tag_name().name() == "OnlineResource")
        })
        .and_then(|r| {
            r.attributes()
                .find(|a| a.name() == "href")
                .map(|a| a.value().to_string())
        })
        .filter(|u| u.starts_with("http"));
    let capability = root
        .children()
        .find(|n| n.tag_name().name() == "Capability")
        .ok_or("Not a WMS (no Capability)")?;
    let mut layers = Vec::new();
    let mut crs: Vec<String> = Vec::new();
    fn walk(
        n: roxmltree::Node,
        depth: usize,
        parent: Option<[f64; 4]>,
        layers: &mut Vec<CapLayer>,
        crs: &mut Vec<String>,
    ) {
        for c in n.children().filter(|c| c.tag_name().name() == "Layer") {
            let extent = geographic_box(c).or(parent);
            for s in c
                .children()
                .filter(|s| matches!(s.tag_name().name(), "CRS" | "SRS"))
            {
                for code in s.text().unwrap_or("").split_whitespace() {
                    if !crs.iter().any(|x| x.eq_ignore_ascii_case(code)) {
                        crs.push(code.to_string());
                    }
                }
            }
            let text = |name: &str| {
                c.children()
                    .find(|x| x.tag_name().name() == name)
                    .and_then(|x| x.text())
                    .map(|t| t.trim().to_string())
                    .unwrap_or_default()
            };
            let name = text("Name");
            let title = text("Title");
            layers.push(CapLayer {
                title: if title.is_empty() {
                    name.clone()
                } else {
                    title
                },
                name,
                depth,
                default: false,
                extent,
                min_scale: 0.0,
            });
            walk(c, depth + 1, extent, layers, crs);
        }
    }
    walk(capability, 0, None, &mut layers, &mut crs);
    if layers.iter().all(|l| l.name.is_empty()) {
        return Err("The WMS offers no layers".into());
    }
    let chosen = CRS_PREFERRED
        .iter()
        .find(|p| crs.iter().any(|c| c.eq_ignore_ascii_case(p)))
        .ok_or(
            "The WMS offers neither Web Mercator (EPSG:3857) nor longitude/latitude (EPSG:4326)",
        )?;
    let base = without_params(url, &["service", "request", "version"]);
    // what Identify can be answered in
    let offered: Vec<String> = root
        .descendants()
        .find(|n| n.tag_name().name() == "GetFeatureInfo")
        .map(|g| {
            g.children()
                .filter(|n| n.tag_name().name() == "Format")
                .filter_map(|n| n.text())
                .map(|t| t.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    let info_format = INFO_PREFERRED
        .iter()
        .find(|p| offered.iter().any(|o| o.eq_ignore_ascii_case(p)))
        .map(|p| p.to_string())
        .or_else(|| offered.first().cloned())
        .unwrap_or_default();
    Ok(Caps {
        title,
        service: Service::Wms,
        url: get_map.unwrap_or(base),
        version,
        crs: chosen.to_string(),
        info_format,
        layers,
    })
}

// ----- state ----------------------------------------------------------------

/// What a service answered, once it has.
type Reply = Arc<Mutex<Option<Result<Caps, String>>>>;

type Delivered = Arc<Mutex<Vec<(String, u64, Result<egui::ColorImage, String>)>>>;

/// A layer's pictures.
#[derive(Default)]
struct View {
    /// The picture in view, what it covers and its address.
    shown: Option<(egui::TextureHandle, [f64; 4], String)>,
    /// The picture asked for: its request, what it covers and its address.
    loading: Option<(u64, [f64; 4], String)>,
    /// The address the view called for, and since when.
    wanted: Option<(String, f64)>,
    error: Option<String>,
}

/// The Add Layer window.
#[derive(Default)]
struct Adding {
    service: Service,
    url: String,
    caps: Option<Caps>,
    checked: Vec<bool>,
    name: String,
    error: Option<String>,
    reply: Option<Reply>,
}

#[derive(Default)]
pub struct LayersState {
    views: HashMap<String, View>,
    delivered: Delivered,
    next: u64,
    adding: Adding,
    /// The name being edited in the Map Layers panel, and its new text.
    renaming: Option<(Rename, String)>,
    /// The Map Layers panel's search text.
    search: String,
    /// The attribute table open, of a DXF layer.
    pub(crate) table: Option<crate::dxf_layer::Table>,
    /// The pictures of the runs of visible DXF layers, bottom first.
    dxf_pictures: Vec<crate::dxf_layer::Picture>,
    /// The Identify box being dragged: where it started and its other
    /// corner, on screen.
    dragging: Option<(Pos2, Pos2)>,
    /// What Identify found where the map was clicked last.
    identified: Option<Identified>,
    answers: Answers,
}

// ----- drawing --------------------------------------------------------------

/// The part of the layer's coordinate system in view, and the picture size
/// that covers it pixel for pixel.
fn wanted_area(
    geo: &Geo,
    view: &crate::map::MapView,
    rect: Rect,
    ppp: f32,
    merc: bool,
) -> Option<([f64; 4], u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for i in 0..=6 {
        for j in 0..=6 {
            let p = rect.min
                + vec2(
                    rect.width() * i as f32 / 6.0,
                    rect.height() * j as f32 / 6.0,
                );
            let Some([lon, lat]) = geo.to_lonlat(view.to_world(rect, p)) else {
                continue;
            };
            let [x, y] = if merc {
                Geo::WebMercator.lonlat_to([lon, lat.clamp(-85.0, 85.0)])?
            } else {
                [lon, lat]
            };
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let mut w = (rect.width() * ppp) as f64;
    let mut h = (rect.height() * ppp) as f64;
    // square pixels: the area grows to the picture's proportions
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let (mut bw, mut bh) = (x1 - x0, y1 - y0);
    if bw / bh > w / h {
        bh = bw * h / w;
    } else {
        bw = bh * w / h;
    }
    let s = (MAX_SIDE / w.max(h)).min(1.0);
    w = (w * s).round().max(16.0);
    h = (h * s).round().max(16.0);
    Some((
        [cx - bw / 2.0, cy - bh / 2.0, cx + bw / 2.0, cy + bh / 2.0],
        w as u32,
        h as u32,
    ))
}

/// A picture of `b` as a grid of quads whose corners go through the
/// project's coordinate transformation.
fn picture_mesh(
    geo: &Geo,
    view: &crate::map::MapView,
    rect: Rect,
    b: [f64; 4],
    merc: bool,
    tex: egui::TextureId,
    color: Color32,
) -> Option<egui::Mesh> {
    const N: u32 = 12;
    let mut mesh = egui::Mesh::with_texture(tex);
    for j in 0..=N {
        for i in 0..=N {
            let (fx, fy) = (i as f64 / N as f64, j as f64 / N as f64);
            let p = [b[0] + fx * (b[2] - b[0]), b[3] - fy * (b[3] - b[1])];
            let lonlat = if merc {
                Geo::WebMercator.to_lonlat(p)?
            } else {
                p
            };
            let world = geo.lonlat_to(lonlat)?;
            mesh.vertices.push(egui::epaint::Vertex {
                pos: view.to_screen(rect, world),
                uv: pos2(fx as f32, fy as f32),
                color,
            });
        }
    }
    for j in 0..N {
        for i in 0..N {
            let a = j * (N + 1) + i;
            mesh.add_triangle(a, a + 1, a + N + 1);
            mesh.add_triangle(a + 1, a + N + 2, a + N + 1);
        }
    }
    Some(mesh)
}

/// Takes in the pictures that arrived.
fn poll(app: &mut EpanetApp, ctx: &egui::Context) {
    let st = &mut app.layers;
    let arrived: Vec<_> = st
        .delivered
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();
    for (key, id, res) in arrived {
        let Some(v) = st.views.get_mut(&key) else {
            continue;
        };
        let Some((_, b, url)) = v.loading.clone().filter(|l| l.0 == id) else {
            continue; // a picture no longer wanted
        };
        v.loading = None;
        match res {
            Ok(img) => {
                let tex =
                    ctx.load_texture(format!("layer {key}"), img, egui::TextureOptions::LINEAR);
                v.shown = Some((tex, b, url));
                v.error = None;
            }
            Err(e) => v.error = Some(e),
        }
    }
}

fn request(st: &mut LayersState, ctx: &egui::Context, key: String, url: String, b: [f64; 4]) {
    st.next += 1;
    let id = st.next;
    st.views.entry(key.clone()).or_default().loading = Some((id, b, url.clone()));
    let delivered = st.delivered.clone();
    let ctx = ctx.clone();
    fetch(url, move |res| {
        let img = match res {
            Ok(r) if r.ok => image::load_from_memory(&r.bytes)
                .map(|i| {
                    let rgba = i.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
                })
                .map_err(|_| {
                    // services answer errors as text or XML
                    let text = String::from_utf8_lossy(&r.bytes);
                    let text = text.trim();
                    if text.is_empty() {
                        "The service sent no picture".to_string()
                    } else {
                        text.chars().take(160).collect()
                    }
                }),
            Ok(r) => Err(format!("{} {}", r.status, r.status_text)),
            Err(e) => Err(e),
        };
        if let Ok(mut q) = delivered.lock() {
            q.push((key, id, img));
        }
        ctx.request_repaint();
    });
}

/// Draws the visible layers over `rect`, and what Identify found.
pub fn draw(app: &mut EpanetApp, ui: &Ui, painter: &egui::Painter, rect: Rect) {
    take_answers(&mut app.layers);
    draw_pictures(app, ui, painter, rect);
    crate::dxf_layer::draw_table_selection(app, painter, rect);
    draw_identified(app, painter, rect);
    crate::dxf_layer::table_window(app, ui.ctx());
}

/// Draws the visible layers over `rect`, bottom one first, asking for new
/// pictures once the view has settled.
fn draw_pictures(app: &mut EpanetApp, ui: &Ui, painter: &egui::Painter, rect: Rect) {
    let ctx = ui.ctx().clone();
    poll(app, &ctx);
    if !app.prefs.map_layers.iter().any(|l| l.visible) {
        return;
    }
    // pictures need the coordinate system; DXF lines are in the network's
    let has_geo = crate::basemap::geo(app).is_ok();
    let mut st = std::mem::take(&mut app.layers);
    let geo = crate::basemap::geo_ref(app).ok().filter(|_| has_geo);
    let now = ui.input(|i| i.time);
    let ppp = ctx.pixels_per_point();
    let visible: Vec<&MapLayer> = app.prefs.map_layers.iter().filter(|l| l.visible).collect();
    let mut runs = 0;
    let mut i = 0;
    while i < visible.len() {
        let layer = visible[i];
        if layer.service == Service::Dxf {
            // the DXF layers that follow one another, drawn as one picture
            let mut j = i + 1;
            while j < visible.len() && visible[j].service == Service::Dxf {
                j += 1;
            }
            if st.dxf_pictures.len() <= runs {
                st.dxf_pictures.push(Default::default());
            }
            crate::dxf_layer::draw_run(
                &mut st.dxf_pictures[runs],
                &visible[i..j],
                &app.view,
                painter,
                rect,
                now,
                &ctx,
            );
            runs += 1;
            i = j;
            continue;
        }
        i += 1;
        let Some(geo) = geo else {
            continue;
        };
        let key = layer.key();
        let merc = mercator(&layer.crs);
        if let Some((b, w, h)) = wanted_area(geo, &app.view, rect, ppp, merc) {
            let url = layer.image_url(b, w, h);
            let v = st.views.entry(key.clone()).or_default();
            let have = v.shown.as_ref().is_some_and(|s| s.2 == url)
                || v.loading.as_ref().is_some_and(|l| l.2 == url);
            if !have {
                match &v.wanted {
                    Some((u, since)) if *u == url && now - since >= SETTLE => {
                        v.wanted = None;
                        request(&mut st, &ctx, key.clone(), url, b);
                    }
                    Some((u, _)) if *u == url => {}
                    _ => v.wanted = Some((url, now)),
                }
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(SETTLE));
            }
        }
        if let Some((tex, b, _)) = st.views.get(&key).and_then(|v| v.shown.as_ref()) {
            let color = Color32::WHITE.gamma_multiply(layer.opacity.clamp(0.0, 1.0));
            if let Some(mesh) = picture_mesh(geo, &app.view, rect, *b, merc, tex.id(), color) {
                painter.add(Shape::mesh(mesh));
            }
        }
    }
    st.dxf_pictures.truncate(runs);
    app.layers = st;
}

// ----- the panel ------------------------------------------------------------

/// The Map Layers panel (see [`crate::dock`]).
pub(crate) fn pane(app: &mut EpanetApp, ui: &mut Ui) {
    let red = Color32::from_rgb(0xc0, 0x39, 0x2b);
    egui::ScrollArea::vertical()
        .id_salt("map_layers")
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if crate::icons::icon_button(ui, crate::icons::Icon::Add, "Add Layer")
                        .on_hover_text(crate::i18n::tr(
                            "Add a layer from a WMS or an ArcGIS REST map service",
                        ))
                        .clicked()
                    {
                        open_add(app);
                    }
                    ui.add_space(8.0);
                    if !app.prefs.map_layers.is_empty() {
                        ui.add(
                            egui::TextEdit::singleline(&mut app.layers.search)
                                .hint_text(crate::i18n::tr("Search layers"))
                                .desired_width(ui.available_width()),
                        );
                        ui.add_space(6.0);
                    }
                    let layers = &app.prefs.map_layers;
                    if layers.is_empty() {
                        ui.label(
                            RichText::new(crate::i18n::tr(
                                "No layers yet: add one from a WMS or an ArcGIS REST map service (Map > Layers > Add Layer).",
                            ))
                            .weak(),
                        );
                        return;
                    }
                    if crate::basemap::crs_def(app).is_none()
                        && layers.iter().any(|l| l.service != Service::Dxf)
                    {
                        ui.label(
                            RichText::new(crate::i18n::tr(
                                "Set the project's coordinate reference system (CRS in the status bar) to show these layers.",
                            ))
                            .color(red),
                        );
                        ui.add_space(4.0);
                    }
                    list(app, ui, red);
                });
        });
}

/// What a click in the list does.
enum Change {
    Remove(usize),
    /// Up (1) or down (-1) one place.
    Move(usize, i32),
    RemoveGroup(String),
    /// Show this box (map coordinates).
    Zoom([f64; 4]),
    /// Open the attribute table of a DXF layer.
    Table(usize),
}

/// The map's scale at the middle of the view, as a scale's denominator, as
/// the server counts it for the pictures asked (pixels of the screen at
/// 96 dpi), or None without the map's coordinate system.
fn map_scale(app: &EpanetApp, pixels_per_point: f32) -> Option<f64> {
    let geo = crate::basemap::geo_ref(app).ok()?;
    let rect = app.export.map_rect?;
    let c = rect.center();
    let a = geo.to_lonlat(app.view.to_world(rect, c))?;
    let b = geo.to_lonlat(app.view.to_world(rect, c + vec2(100.0, 0.0)))?;
    let (la, lb) = (a[1].to_radians(), b[1].to_radians());
    let h = ((lb - la) / 2.0).sin().powi(2)
        + la.cos() * lb.cos() * ((b[0] - a[0]).to_radians() / 2.0).sin().powi(2);
    let meters = 2.0 * 6_371_008.8 * h.sqrt().asin();
    let pixels = 100.0 * pixels_per_point as f64;
    (meters > 0.0).then(|| meters / pixels / (0.0254 / 96.0))
}

/// The box of the lines of the layers `ls` (DXF layers have one).
/// Where a layer has data on the map: a DXF layer's lines, a WMS or ArcGIS
/// layer's extent (with the project's coordinate system).
fn layer_bounds(l: &MapLayer, geo: Option<&Geo>) -> Option<[f64; 4]> {
    l.lines.0.bounds.or_else(|| extent_on_map(geo?, l.extent?))
}

fn layers_bounds(bounds: impl IntoIterator<Item = Option<[f64; 4]>>) -> Option<[f64; 4]> {
    bounds.into_iter().flatten().reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })
}

/// The layers, the top one first as they are drawn, under the names of
/// their groups.
fn list(app: &mut EpanetApp, ui: &mut Ui, red: Color32) {
    let n = app.prefs.map_layers.len();
    // as the pictures are drawn: none without the map's coordinate system
    let has_geo = crate::basemap::geo(app).is_ok();
    let scale = map_scale(app, ui.ctx().pixels_per_point()).filter(|_| has_geo);
    let geo = crate::basemap::geo_ref(app).ok().filter(|_| has_geo);
    let bounds: Vec<Option<[f64; 4]>> = app
        .prefs
        .map_layers
        .iter()
        .map(|l| layer_bounds(l, geo))
        .collect();
    let mut change = None;
    let mut renaming = std::mem::take(&mut app.layers.renaming);
    let mut renamed = None;
    // the search: layers whose names (or whose group's) hold the text
    let q = app.layers.search.trim().to_lowercase();
    let found = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
    let mut any = false;
    let mut k = n;
    while k > 0 {
        // the run of layers of one group, from the top
        let group = app.prefs.map_layers[k - 1].group.clone();
        let mut first = k - 1;
        while first > 0 && app.prefs.map_layers[first - 1].group == group {
            first -= 1;
        }
        let members = first..k;
        let whole_group = !group.is_empty() && found(&group);
        let shown: Vec<usize> = members
            .clone()
            .rev()
            .filter(|&j| whole_group || found(&app.prefs.map_layers[j].name))
            .collect();
        if shown.is_empty() {
            k = first;
            continue;
        }
        any = true;
        let group_box = layers_bounds(bounds[members.clone()].iter().copied());
        egui::Frame::group(ui.style())
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !group.is_empty() {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if glyph_button(ui, true, Glyph::Remove, "Remove the group").clicked() {
                                change = Some(Change::RemoveGroup(group.clone()));
                            }
                            if let Some(b) = group_box
                                && glyph_button(ui, true, Glyph::Zoom, "Zoom to the group")
                                    .clicked()
                            {
                                change = Some(Change::Zoom(b));
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    let layers = &mut app.prefs.map_layers[members.clone()];
                                    let mut all = layers.iter().all(|l| l.visible);
                                    if ui
                                        .add(crate::widgets::Checkbox::new(&mut all, ""))
                                        .changed()
                                    {
                                        for l in layers.iter_mut() {
                                            l.visible = all;
                                        }
                                    }
                                    if let Some(done) = name_field(
                                        ui,
                                        &mut renaming,
                                        Rename::Group(group.clone()),
                                        &group,
                                        RichText::new(&group).strong(),
                                        &group,
                                    ) {
                                        renamed = Some(done);
                                    }
                                },
                            );
                        });
                    });
                }
                for &j in &shown {
                    let key = app.prefs.map_layers[j].key();
                    let view = app.layers.views.get(&key);
                    let loading = view.is_some_and(|v| v.loading.is_some());
                    let error = view.and_then(|v| v.error.clone());
                    let l = &mut app.prefs.map_layers[j];
                    let indent = if group.is_empty() { 0.0 } else { 16.0 };
                    ui.horizontal(|ui| {
                        ui.add_space(indent);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if glyph_button(ui, true, Glyph::Remove, "Remove").clicked() {
                                change = Some(Change::Remove(j));
                            }
                            if glyph_button(ui, j > 0, Glyph::Down, "Move down").clicked() {
                                change = Some(Change::Move(j, -1));
                            }
                            if glyph_button(ui, j + 1 < n, Glyph::Up, "Move up").clicked() {
                                change = Some(Change::Move(j, 1));
                            }
                            if l.service == Service::Dxf
                                && glyph_button(ui, true, Glyph::Table, "Open Attribute Table")
                                    .clicked()
                            {
                                change = Some(Change::Table(j));
                            }
                            if let Some(b) = bounds[j]
                                && glyph_button(ui, true, Glyph::Zoom, "Zoom to Layer").clicked()
                            {
                                change = Some(Change::Zoom(b));
                            }
                            if loading {
                                ui.spinner();
                            }
                            // the name in the room the buttons leave
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(crate::widgets::Checkbox::new(&mut l.visible, ""));
                                    let tip =
                                        format!("{}\n{}\n{}", l.name, l.service.label(), l.url);
                                    if let Some(done) = name_field(
                                        ui,
                                        &mut renaming,
                                        Rename::Layer(j),
                                        &l.name,
                                        RichText::new(&l.name),
                                        &tip,
                                    ) {
                                        renamed = Some(done);
                                    }
                                },
                            );
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(indent);
                        if l.service == Service::Dxf {
                            ui.color_edit_button_srgb(&mut l.color)
                                .on_hover_text(crate::i18n::tr("Line color"));
                            if l.lines.0.has_polygons {
                                crate::widgets::checkbox(ui, &mut l.fill, "Fill").on_hover_text(
                                    crate::i18n::tr("Fill the polygons (closed lines)"),
                                );
                            }
                            if !l.lines.0.texts.is_empty() {
                                crate::widgets::checkbox(ui, &mut l.labels, "Labels")
                                    .on_hover_text(crate::i18n::tr(
                                        "Show the drawing's texts as labels",
                                    ));
                            }
                        }
                        ui.label(crate::i18n::tr("Opacity"));
                        let mut o = l.opacity as f64;
                        crate::widgets::slider(ui, true, &mut o, 0.0..=1.0, false, None);
                        l.opacity = o as f32;
                    });
                    // too far out for the server to draw it
                    if let Some(s) = scale
                        && l.min_scale > 0.0
                        && s > l.min_scale
                    {
                        let text = crate::i18n::trf(
                            "Shown from 1:{} closer: zoom in to see it.",
                            &[&format!("{:.0}", l.min_scale)],
                        );
                        ui.horizontal(|ui| {
                            ui.add_space(indent);
                            ui.add(egui::Label::new(RichText::new(text).weak().small()).wrap());
                        });
                    }
                    if let Some(e) = error {
                        ui.horizontal(|ui| {
                            ui.add_space(indent);
                            ui.add(egui::Label::new(RichText::new(e).color(red).small()).wrap());
                        });
                    }
                }
            });
        ui.add_space(4.0);
        k = first;
    }
    if !any {
        ui.label(RichText::new(crate::i18n::tr("No layers match the search.")).weak());
    }
    app.layers.renaming = renaming;
    let layers = &mut app.prefs.map_layers;
    match renamed {
        Some((Rename::Layer(j), name)) => {
            if let Some(l) = layers.get_mut(j) {
                l.name = name;
            }
        }
        Some((Rename::Group(old), name)) => {
            for l in layers.iter_mut().filter(|l| l.group == old) {
                l.group = name.clone();
            }
        }
        None => {}
    }
    let gone: Vec<MapLayer> = match change {
        Some(Change::Remove(j)) => vec![layers.remove(j)],
        Some(Change::Move(j, d)) => {
            layers.swap(j, (j as i32 + d) as usize);
            Vec::new()
        }
        Some(Change::RemoveGroup(g)) => {
            let (out, keep) = std::mem::take(layers)
                .into_iter()
                .partition(|l| l.group == g);
            *layers = keep;
            out
        }
        Some(Change::Zoom(b)) => {
            crate::dxf_layer::zoom_to(app, b);
            Vec::new()
        }
        Some(Change::Table(j)) => {
            crate::dxf_layer::open_table(app, j);
            Vec::new()
        }
        None => Vec::new(),
    };
    for l in gone {
        app.layers.views.remove(&l.key());
    }
}

/// What is being renamed in the Map Layers panel.
#[derive(Clone, Debug, PartialEq)]
enum Rename {
    Layer(usize),
    Group(String),
}

/// A layer's or a group's name: double-click it (or right-click > Rename) to
/// rename it, Enter to keep the new name, Escape to leave it. Returns what
/// was renamed and its new name.
fn name_field(
    ui: &mut Ui,
    renaming: &mut Option<(Rename, String)>,
    what: Rename,
    name: &str,
    text: RichText,
    tip: &str,
) -> Option<(Rename, String)> {
    match renaming {
        Some((r, buf)) if *r == what => {
            let id = egui::Id::new("map_layer_rename");
            let resp = ui.add(
                egui::TextEdit::singleline(buf)
                    .id(id)
                    .desired_width(ui.available_width()),
            );
            if !resp.has_focus() && !resp.lost_focus() {
                resp.request_focus();
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                *renaming = None;
                return None;
            }
            if resp.lost_focus() {
                let (r, new) = renaming.take()?;
                let new = new.trim().to_string();
                return (!new.is_empty() && new != name).then_some((r, new));
            }
            None
        }
        _ => {
            let resp = ui
                .add(
                    egui::Label::new(text)
                        .truncate()
                        .sense(egui::Sense::click()),
                )
                .on_hover_text(format!(
                    "{tip}\n\n{}",
                    crate::i18n::tr("Double-click to rename")
                ));
            let mut start = resp.double_clicked();
            resp.context_menu(|ui| {
                if ui.button(crate::i18n::tr("Rename")).clicked() {
                    start = true;
                    ui.close();
                }
            });
            if start {
                *renaming = Some((what, name.to_string()));
            }
            None
        }
    }
}

#[derive(Clone, Copy)]
enum Glyph {
    Up,
    Down,
    Remove,
    /// Zoom to the extent (the toolbar's Full Extent icon).
    Zoom,
    /// A small table.
    Table,
}

/// A small button with a drawn arrow or cross (the interface font has no
/// such symbols).
fn glyph_button(ui: &mut Ui, enabled: bool, glyph: Glyph, tip: &str) -> Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), sense);
    let v = ui.visuals();
    if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, 3.0, v.widgets.hovered.weak_bg_fill);
    }
    let color = if enabled {
        v.text_color()
    } else {
        v.weak_text_color().gamma_multiply(0.5)
    };
    let c = rect.center();
    let d = 4.5;
    match glyph {
        Glyph::Up | Glyph::Down => {
            let s = if matches!(glyph, Glyph::Up) {
                -1.0
            } else {
                1.0
            };
            ui.painter().add(Shape::convex_polygon(
                vec![
                    c + vec2(-d, -s * d * 0.6),
                    c + vec2(d, -s * d * 0.6),
                    c + vec2(0.0, s * d * 0.8),
                ],
                color,
                egui::Stroke::NONE,
            ));
        }
        Glyph::Zoom => {
            // the toolbar's Full Extent icon
            crate::icons::paint(ui.painter(), crate::icons::Icon::FullExtent, c, 17.0, color);
        }
        Glyph::Table => {
            let s = egui::Stroke::new(1.2, color);
            let r = Rect::from_center_size(c, vec2(12.0, 10.0));
            ui.painter()
                .rect_stroke(r, 1.0, s, egui::StrokeKind::Middle);
            ui.painter().hline(r.x_range(), r.top() + 3.5, s);
            ui.painter().hline(r.x_range(), r.top() + 6.8, s);
            ui.painter()
                .vline(r.left() + 4.5, r.top() + 3.5..=r.bottom(), s);
        }
        Glyph::Remove => {
            let s = egui::Stroke::new(1.6, color);
            ui.painter()
                .line_segment([c - vec2(d, d), c + vec2(d, d)], s);
            ui.painter()
                .line_segment([c + vec2(-d, d), c + vec2(d, -d)], s);
        }
    }
    resp.on_hover_text(crate::i18n::tr(tip))
}

// ----- adding a layer ---------------------------------------------------------

/// Opens the Add Layer window (and the panel).
pub fn open_add(app: &mut EpanetApp) {
    app.prefs.hide_layers = false;
    app.prefs.docks.activate(crate::dock::Pane::Layers);
    let last = app.prefs.layer_urls.first().cloned().unwrap_or_default();
    let st = &mut app.layers.adding;
    if st.url.is_empty() {
        st.service = guess_service(&last).unwrap_or_default();
        st.url = last;
    }
    st.error = None;
    app.dialog = crate::app::Dialog::AddLayer;
}

/// Reads what the service at the address typed offers.
fn connect(app: &mut EpanetApp, ctx: &egui::Context) {
    let st = &mut app.layers.adding;
    let url = st.url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        st.error = Some("Enter the service's address (http:// or https://)".into());
        return;
    }
    if let Some(s) = guess_service(&url) {
        st.service = s;
    }
    let service = st.service;
    st.caps = None;
    st.error = None;
    let reply = Arc::new(Mutex::new(None));
    st.reply = Some(reply.clone());
    let ctx = ctx.clone();
    let source = url.clone();
    fetch(caps_url(service, &url), move |res| {
        let caps = match res {
            Ok(r) if r.ok => {
                let text = crate::io::decode_text(&r.bytes);
                match service {
                    Service::ArcGis => parse_arcgis(&text, &source),
                    Service::Wms | Service::Dxf => parse_wms(&text, &source),
                }
            }
            Ok(r) => Err(format!("{} {}", r.status, r.status_text)),
            Err(e) => Err(format!("Could not reach the service: {e}")),
        };
        if let Ok(mut r) = reply.lock() {
            *r = Some(caps);
        }
        ctx.request_repaint();
    });
    let urls = &mut app.prefs.layer_urls;
    urls.retain(|u| *u != url);
    urls.insert(0, url);
    urls.truncate(MAX_URLS);
}

/// Takes in what the service answered.
/// A name for the group of a service's layers: an ArcGIS service's name in
/// its address ("…/National/CadastralMap_GR/MapServer": "Cadastral Map GR"),
/// a WMS's title, or (a WMS called just "WMS") a name from its address.
fn suggested_group(c: &Caps) -> String {
    let path = c.url.split('?').next().unwrap_or(&c.url);
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let from_url = || match c.service {
        Service::ArcGis => segments
            .iter()
            .position(|s| s.eq_ignore_ascii_case("MapServer"))
            .and_then(|i| i.checked_sub(1))
            .map(|i| segments[i]),
        Service::Wms | Service::Dxf => segments
            .iter()
            .rev()
            .find(|s| {
                let s = s.to_ascii_lowercase();
                !(s.contains("wms") || s == "ows" || s.ends_with(".php") || s.contains("cgi"))
            })
            .copied()
            .filter(|s| !s.contains(':') && !s.contains('.')),
    };
    let title = c.title.trim();
    let generic = title.is_empty()
        || ["wms", "web map service", "ows", "layers"]
            .iter()
            .any(|g| title.eq_ignore_ascii_case(g));
    match c.service {
        Service::Wms if !generic => title.to_string(),
        _ => from_url()
            .map(pretty)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if generic {
                    host(&c.url)
                } else {
                    title.to_string()
                }
            }),
    }
}

/// "CadastralMap_GR" as "Cadastral Map GR".
fn pretty(s: &str) -> String {
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for ch in s.chars() {
        let ch = if ch == '_' || ch == '-' { ' ' } else { ch };
        if ch.is_uppercase() && prev.is_some_and(|p| p.is_lowercase()) {
            out.push(' ');
        }
        out.push(ch);
        prev = Some(ch);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The host of an address.
fn host(url: &str) -> String {
    url.split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(url)
        .to_string()
}

fn take_caps(st: &mut Adding) {
    let Some(caps) = st.reply.as_ref().and_then(|r| r.lock().ok()?.take()) else {
        return;
    };
    st.reply = None;
    match caps {
        Ok(c) => {
            st.checked = c.layers.iter().map(|l| l.default).collect();
            st.name = suggested_group(&c);
            st.caps = Some(c);
        }
        Err(e) => st.error = Some(e),
    }
}

/// The layers the window describes, one for each layer chosen (of a group
/// chosen with some of its layers, those layers), all in one group; none if
/// nothing can be added.
fn chosen(st: &Adding) -> Vec<MapLayer> {
    let Some(caps) = st.caps.as_ref() else {
        return Vec::new();
    };
    let group = if st.name.trim().is_empty() {
        suggested_group(caps)
    } else {
        st.name.trim().to_string()
    };
    let on = |k: usize| st.checked.get(k).copied().unwrap_or(false);
    let mut out = Vec::new();
    for (k, l) in caps.layers.iter().enumerate() {
        if !on(k) || l.name.is_empty() {
            continue;
        }
        let inner_chosen = descendants(&caps.layers, k).any(on);
        if inner_chosen {
            continue;
        }
        out.push(MapLayer {
            name: l.title.clone(),
            service: caps.service,
            url: caps.url.clone(),
            layers: vec![l.name.clone()],
            version: caps.version.clone(),
            crs: caps.crs.clone(),
            info_format: caps.info_format.clone(),
            group: group.clone(),
            extent: l.extent,
            min_scale: l.min_scale,
            ..Default::default()
        });
    }
    // an ArcGIS service with nothing chosen: all it shows by itself
    if out.is_empty() && caps.service == Service::ArcGis && !st.checked.iter().any(|c| *c) {
        out.push(MapLayer {
            name: group.clone(),
            service: caps.service,
            url: caps.url.clone(),
            crs: caps.crs.clone(),
            info_format: caps.info_format.clone(),
            group,
            // the service's
            extent: caps.layers.first().and_then(|l| l.extent),
            ..Default::default()
        });
    }
    out
}

/// The positions of the layers inside the `k`th of `layers` (listed after it,
/// deeper).
fn descendants(layers: &[CapLayer], k: usize) -> impl Iterator<Item = usize> + '_ {
    let depth = layers[k].depth;
    (k + 1..layers.len()).take_while(move |&j| layers[j].depth > depth)
}

/// Map services the Add Layer window offers as examples: (name, service,
/// address).
const EXAMPLES: [(&str, Service, &str); 6] = [
    (
        "Greece: Hellenic Cadastre (Ktimatologio)",
        Service::Wms,
        "https://gis.ktimanet.gr/wms/wmsopen/wmsserver.aspx",
    ),
    (
        "Cyprus: Cadastral map (Greek)",
        Service::ArcGis,
        "https://eservices.dls.moi.gov.cy/arcgis/rest/services/National/CadastralMap_GR/MapServer",
    ),
    (
        "Cyprus: Cadastral map (English)",
        Service::ArcGis,
        "https://eservices.dls.moi.gov.cy/arcgis/rest/services/National/CadastralMap_EN/MapServer",
    ),
    (
        "Cyprus: Orthophotos 2019",
        Service::ArcGis,
        "https://eservices.dls.moi.gov.cy/arcgis/rest/services/BASEMAPS/Orthoimagery_2019_WebMercator/MapServer",
    ),
    (
        "Cyprus: Orthophotos 2014 (10 cm)",
        Service::ArcGis,
        "https://eservices.dls.moi.gov.cy/arcgis/rest/services/BASEMAPS/Imagery_Orthophoto_2014_10cm/MapServer",
    ),
    (
        "World: OpenStreetMap (terrestris)",
        Service::Wms,
        "https://ows.terrestris.de/osm/service",
    ),
];

/// The Add Layer window: a service's address, its layers to choose from.
pub fn dialog(app: &mut EpanetApp, ui: &mut Ui) -> bool {
    let ctx = ui.ctx().clone();
    take_caps(&mut app.layers.adding);
    ui.set_min_width(560.0);
    let recent = app.prefs.layer_urls.clone();
    let mut go = false;
    {
        let st = &mut app.layers.adding;
        ui.horizontal(|ui| {
            ui.label(crate::i18n::tr("Service"));
            ui.add_space(8.0);
            for s in [Service::Wms, Service::ArcGis] {
                crate::widgets::radio_value(ui, &mut st.service, s, s.label());
                ui.add_space(12.0);
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("URL");
            let r = ui.add(
                egui::TextEdit::singleline(&mut st.url)
                    .desired_width(400.0)
                    .hint_text("https://…/MapServer  or  https://…/wms"),
            );
            if r.changed()
                && let Some(s) = guess_service(&st.url)
            {
                st.service = s;
            }
            go = ui.button(crate::i18n::tr("Connect")).clicked()
                || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::i18n::tr("Examples")).weak());
            egui::ComboBox::from_id_salt("layer_examples")
                .selected_text("…")
                .width(400.0)
                .show_ui(ui, |ui| {
                    for (name, service, url) in EXAMPLES {
                        let r = ui.selectable_label(false, crate::i18n::tr(name));
                        if r.on_hover_text(url).clicked() {
                            st.url = url.to_string();
                            st.service = service;
                            go = true;
                        }
                    }
                });
        });
        if !recent.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::i18n::tr("Used before")).weak());
                egui::ComboBox::from_id_salt("layer_urls")
                    .selected_text("…")
                    .width(400.0)
                    .show_ui(ui, |ui| {
                        for u in &recent {
                            if ui.selectable_label(false, u).clicked() {
                                st.url = u.clone();
                                if let Some(s) = guess_service(u) {
                                    st.service = s;
                                }
                                go = true;
                            }
                        }
                    });
            });
        }
    }
    if go {
        connect(app, &ctx);
    }
    let st = &mut app.layers.adding;
    ui.add_space(8.0);
    if st.reply.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(crate::i18n::tr("Connecting…"));
        });
    }
    if let Some(e) = &st.error {
        ui.label(RichText::new(e).color(Color32::from_rgb(0xc0, 0x39, 0x2b)));
    }
    if let Some(caps) = &st.caps {
        ui.label(RichText::new(&caps.title).strong());
        ui.label(
            RichText::new(match caps.service {
                Service::Wms | Service::Dxf => format!("WMS {} · {}", caps.version, caps.crs),
                Service::ArcGis => crate::i18n::tr("ArcGIS REST map service").to_string(),
            })
            .weak(),
        );
        ui.add_space(4.0);
        egui::Frame::NONE
            .fill(ui.visuals().extreme_bg_color)
            .inner_margin(6)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("layer_caps")
                    .max_height(260.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let mut toggled = None;
                        for (k, l) in caps.layers.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.add_space(l.depth as f32 * 16.0);
                                if l.name.is_empty() {
                                    ui.label(RichText::new(&l.title).strong());
                                } else if crate::widgets::checkbox(ui, &mut st.checked[k], &l.title)
                                    .changed()
                                {
                                    toggled = Some(k);
                                }
                            });
                        }
                        // a group checked or not: its layers with it
                        if let Some(k) = toggled {
                            let on = st.checked[k];
                            for j in descendants(&caps.layers, k).collect::<Vec<_>>() {
                                st.checked[j] = on;
                            }
                        }
                    });
            });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(crate::i18n::tr("Group"));
            ui.add(egui::TextEdit::singleline(&mut st.name).desired_width(400.0));
        });
    }
    ui.add_space(10.0);
    let layers = chosen(st);
    let mut close = false;
    match crate::dialogs::buttons(ui, &["Add", "Cancel"]) {
        Some(0) => match layers.first().map(|l| l.group.clone()) {
            Some(group) => {
                app.status = format!("Added {} map layers in {group}", layers.len());
                app.prefs.map_layers.extend(layers);
                app.prefs.hide_layers = false;
                app.prefs.docks.activate(crate::dock::Pane::Layers);
                app.layers.adding = Adding::default();
                close = true;
            }
            None => {
                app.layers.adding.error = Some(if app.layers.adding.caps.is_none() {
                    "Connect to a service first".into()
                } else {
                    "Choose at least one layer".into()
                })
            }
        },
        Some(_) => close = true,
        None => {}
    }
    close
}

// ----- identify ---------------------------------------------------------------

/// A feature Identify found: its layer, its name, its fields and its shape
/// (in Web Mercator: points, lines or rings) for the map.
#[derive(Clone, Debug, Default, PartialEq)]
struct Feature {
    layer: String,
    name: String,
    fields: Vec<(String, String)>,
    shape: Vec<Vec<[f64; 2]>>,
    closed: bool,
    /// Its layer's place in the Map Layers panel, the top one 0.
    rank: usize,
    /// Whether its shape is in map coordinates (a DXF layer's) rather than
    /// in Web Mercator.
    world: bool,
}

/// The answers of the layers asked: (the click, the layer, its features).
type Answers = Arc<Mutex<Vec<(u64, String, usize, Result<Vec<Feature>, String>)>>>;

/// What Identify found where the map was clicked last.
#[derive(Default)]
struct Identified {
    id: u64,
    /// The point clicked, in map coordinates.
    at: [f64; 2],
    /// The layers not answered yet.
    waiting: usize,
    features: Vec<Feature>,
    errors: Vec<String>,
    /// The feature shown on the map.
    chosen: Option<usize>,
    /// Whether the user chose it (else the top layer's first is shown).
    picked: bool,
    /// The box selected in, when a box was dragged (map coordinates).
    boxed: Option<[f64; 4]>,
}

fn value_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// An ArcGIS geometry's parts (points, paths or rings), and whether they close.
fn arcgis_shape(g: &serde_json::Value) -> (Vec<Vec<[f64; 2]>>, bool) {
    let xy = |p: &serde_json::Value| -> Option<[f64; 2]> {
        let a = p.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])
    };
    let parts = |key: &str| -> Vec<Vec<[f64; 2]>> {
        g.get(key)
            .and_then(|v| v.as_array())
            .map(|ps| {
                ps.iter()
                    .filter_map(|part| {
                        part.as_array()
                            .map(|pts| pts.iter().filter_map(xy).collect())
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    if let (Some(x), Some(y)) = (
        g.get("x").and_then(|v| v.as_f64()),
        g.get("y").and_then(|v| v.as_f64()),
    ) {
        return (vec![vec![[x, y]]], false);
    }
    let rings = parts("rings");
    if !rings.is_empty() {
        return (rings, true);
    }
    let paths = parts("paths");
    if !paths.is_empty() {
        return (paths, false);
    }
    let points = g
        .get("points")
        .and_then(|v| v.as_array())
        .map(|ps| ps.iter().filter_map(xy).map(|p| vec![p]).collect())
        .unwrap_or_default();
    (points, false)
}

/// The features in a layer's answer to Identify.
fn parse_identify(layer: &str, text: &str) -> Result<Vec<Feature>, String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        // a WMS answering in text or HTML: its text, as one field
        let lower = text.to_ascii_lowercase();
        if lower.contains("serviceexception") {
            let msg = parse_xml(text)
                .ok()
                .and_then(|d| {
                    d.descendants()
                        .find(|n| n.tag_name().name() == "ServiceException")
                        .and_then(|n| n.text().map(|t| t.trim().to_string()))
                })
                .unwrap_or_else(|| "The service could not answer".into());
            return Err(msg);
        }
        let plain = strip_tags(text);
        return Ok(if plain.trim().is_empty() {
            Vec::new()
        } else {
            vec![Feature {
                layer: layer.into(),
                name: layer.into(),
                fields: vec![(String::new(), plain.trim().to_string())],
                ..Default::default()
            }]
        });
    };
    if let Some(e) = v.get("error") {
        return Err(e
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("The service answered with an error")
            .to_string());
    }
    let fields = |o: Option<&serde_json::Value>| -> Vec<(String, String)> {
        o.and_then(|a| a.as_object())
            .map(|m| m.iter().map(|(k, v)| (k.clone(), value_text(v))).collect())
            .unwrap_or_default()
    };
    // ArcGIS: results, each of a layer
    if let Some(results) = v.get("results").and_then(|r| r.as_array()) {
        return Ok(results
            .iter()
            .enumerate()
            .map(|(k, r)| {
                let (shape, closed) = r.get("geometry").map(arcgis_shape).unwrap_or_default();
                let name = r
                    .get("value")
                    .map(value_text)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("{}", k + 1));
                Feature {
                    layer: r
                        .get("layerName")
                        .and_then(|n| n.as_str())
                        .unwrap_or(layer)
                        .to_string(),
                    name,
                    fields: fields(r.get("attributes")),
                    shape,
                    closed,
                    rank: 0,
                    world: false,
                }
            })
            .collect());
    }
    // a WMS answering in GeoJSON
    if let Some(features) = v.get("features").and_then(|f| f.as_array()) {
        return Ok(features
            .iter()
            .enumerate()
            .map(|(k, f)| Feature {
                layer: layer.into(),
                name: f
                    .get("id")
                    .map(value_text)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("{}", k + 1)),
                fields: fields(f.get("properties")),
                ..Default::default()
            })
            .collect());
    }
    Ok(Vec::new())
}

/// Text without its HTML tags.
fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for ch in s.chars() {
        match ch {
            '<' => inside = true,
            '>' => {
                inside = false;
                out.push(' ');
            }
            _ if !inside => out.push(ch),
            _ => {}
        }
    }
    out.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The features of the visible DXF layers that `find` picks out of each.
fn dxf_features(app: &EpanetApp, find: impl Fn(&LineSet) -> Vec<usize>) -> Vec<Feature> {
    let n = app.prefs.map_layers.len();
    let mut features = Vec::new();
    for (k, l) in app.prefs.map_layers.iter().enumerate() {
        if !l.visible || l.service != Service::Dxf {
            continue;
        }
        let set = &l.lines.0;
        for i in find(set) {
            let e = &set.entities[i];
            let kind = e.kind.name();
            features.push(Feature {
                layer: l.name.clone(),
                name: if e.handle.is_empty() {
                    format!("{kind} {}", i + 1)
                } else {
                    format!("{kind} {}", e.handle)
                },
                fields: set.fields(i),
                shape: vec![set.lines[i].clone()],
                closed: false,
                rank: n - 1 - k,
                world: true,
            });
        }
    }
    features
}

/// The most features one box selection lists.
const MAX_BOX_FEATURES: usize = 1000;

/// Identify with a box dragged on the map (from `a` to `b`, on screen): the
/// features of the visible DXF layers in it (web layers answer only about a
/// point).
pub fn identify_box(app: &mut EpanetApp, rect: Rect, a: Pos2, b: Pos2) {
    let (p, q) = (app.view.to_world(rect, a), app.view.to_world(rect, b));
    let bx = [
        p[0].min(q[0]),
        p[1].min(q[1]),
        p[0].max(q[0]),
        p[1].max(q[1]),
    ];
    if !app
        .prefs
        .map_layers
        .iter()
        .any(|l| l.visible && l.service == Service::Dxf)
    {
        app.status = crate::i18n::tr(
            "Select with a box in DXF map layers; click to identify in web map layers",
        )
        .to_string();
        return;
    }
    let mut features = dxf_features(app, |set| set.in_box(bx, MAX_BOX_FEATURES));
    features.sort_by_key(|f| f.rank);
    let more = features.len() > MAX_BOX_FEATURES;
    features.truncate(MAX_BOX_FEATURES);
    app.status = if more {
        crate::i18n::trf("Showing the first {} features", &[&MAX_BOX_FEATURES])
    } else {
        crate::i18n::trf("{} features selected", &[&features.len()])
    };
    show_identify_results(app);
    let st = &mut app.layers;
    st.next += 1;
    st.identified = Some(Identified {
        id: st.next,
        at: [(bx[0] + bx[2]) / 2.0, (bx[1] + bx[3]) / 2.0],
        chosen: (!features.is_empty()).then_some(0),
        features,
        boxed: Some(bx),
        ..Default::default()
    });
}

/// The Identify tool's box: dragged on the map, it selects what is in it.
/// Returns whether it took the pointer (the map is not panned then).
pub fn identify_drag(app: &mut EpanetApp, rect: Rect, response: &egui::Response) -> bool {
    if app.tool != crate::app::Tool::Identify {
        return false;
    }
    let (origin, latest) = response
        .ctx
        .input(|i| (i.pointer.press_origin(), i.pointer.latest_pos()));
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(a) = origin
    {
        app.layers.dragging = Some((a, latest.unwrap_or(a)));
    }
    let Some((a, mut b)) = app.layers.dragging else {
        return false;
    };
    if let Some(p) = latest {
        b = p;
    }
    if response.drag_stopped() {
        app.layers.dragging = None;
        identify_box(app, rect, a, b);
    } else {
        app.layers.dragging = Some((a, b));
    }
    true
}

/// Asks the visible map layers for their features at screen point `p`.
pub fn identify(app: &mut EpanetApp, rect: Rect, p: Pos2) {
    let world = app.view.to_world(rect, p);
    // web layers are asked; DXF layers' lines are looked at here
    let asked = |l: &MapLayer| l.visible && l.service != Service::Dxf;
    let dxf = |l: &MapLayer| l.visible && l.service == Service::Dxf;
    let any_dxf = app.prefs.map_layers.iter().any(dxf);
    if !app.prefs.map_layers.iter().any(asked) && !any_dxf {
        app.status = "There is no map layer shown to identify (Map > Layers > Add Layer)".into();
        return;
    }
    let n = app.prefs.map_layers.len();
    let tol = 6.0 / app.view.scale;
    let mut features = dxf_features(app, |set| set.hits(world, tol, 20));
    let web = app.prefs.map_layers.iter().any(asked);
    let geo_ok = crate::basemap::geo(app).is_ok();
    if web && !geo_ok && !any_dxf {
        app.status =
            "Set the project's coordinate reference system (CRS in the status bar) to identify features"
                .into();
        return;
    }
    let ppp = app.ctx.pixels_per_point();
    let mut asks = Vec::new();
    let geo = crate::basemap::geo_ref(app).ok().filter(|_| geo_ok && web);
    let web_layers = if geo.is_some() {
        &app.prefs.map_layers[..]
    } else {
        &[]
    };
    for (k, l) in web_layers.iter().enumerate().filter(|(_, l)| asked(l)) {
        let Some(geo) = geo else {
            break;
        };
        let merc = mercator(&l.crs);
        let (Some((b, w, h)), Some([lon, lat])) = (
            wanted_area(geo, &app.view, rect, ppp, merc),
            geo.to_lonlat(world),
        ) else {
            continue;
        };
        let xy = if merc {
            match Geo::WebMercator.lonlat_to([lon, lat.clamp(-85.0, 85.0)]) {
                Some(xy) => xy,
                None => continue,
            }
        } else {
            [lon, lat]
        };
        let ij = [
            ((xy[0] - b[0]) / (b[2] - b[0]) * w as f64).round() as i64,
            ((b[3] - xy[1]) / (b[3] - b[1]) * h as f64).round() as i64,
        ];
        asks.push((l.name.clone(), n - 1 - k, l.identify_url(b, w, h, xy, ij)));
    }
    let mut errors = Vec::new();
    if web && !geo_ok {
        errors.push(crate::i18n::tr(
            "Set the project's coordinate reference system (CRS in the status bar) to identify features",
        )
        .to_string());
    }
    features.sort_by_key(|f| f.rank);
    show_identify_results(app);
    let st = &mut app.layers;
    st.next += 1;
    let id = st.next;
    st.identified = Some(Identified {
        id,
        at: world,
        waiting: asks.len(),
        chosen: (!features.is_empty()).then_some(0),
        features,
        errors,
        ..Default::default()
    });
    for (layer, rank, url) in asks {
        let answers = st.answers.clone();
        let ctx = app.ctx.clone();
        fetch(url, move |res| {
            let found = match res {
                Ok(r) if r.ok => parse_identify(&layer, &crate::io::decode_text(&r.bytes)),
                Ok(r) => Err(format!("{} {}", r.status, r.status_text)),
                Err(e) => Err(e),
            };
            if let Ok(mut q) = answers.lock() {
                q.push((id, layer, rank, found));
            }
            ctx.request_repaint();
        });
    }
}

/// Takes in the layers' answers to the last Identify.
fn take_answers(st: &mut LayersState) {
    let answers: Vec<_> = st
        .answers
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();
    let Some(found) = st.identified.as_mut() else {
        return;
    };
    let chosen = found.chosen.and_then(|k| found.features.get(k).cloned());
    let mut came = false;
    for (id, layer, rank, res) in answers {
        if id != found.id {
            continue; // an earlier click's
        }
        found.waiting = found.waiting.saturating_sub(1);
        match res {
            Ok(fs) => found
                .features
                .extend(fs.into_iter().map(|f| Feature { rank, ..f })),
            Err(e) => found.errors.push(format!("{layer}: {e}")),
        }
        came = true;
    }
    if !came {
        return;
    }
    // as the layers are in the panel, the top one first; the feature the
    // user chose stays chosen, else the top layer's first is
    found.features.sort_by_key(|f| f.rank);
    found.chosen = match chosen.filter(|_| found.picked) {
        Some(c) => found.features.iter().position(|f| *f == c),
        None => (!found.features.is_empty()).then_some(0),
    };
}

/// The Identify Results panel (see [`crate::dock`]): the features found where
/// the map was clicked last, by layer as the layers are in the Map Layers
/// panel, each with its fields; the one chosen is outlined on the map.
/// Opens the Identify Results panel, as the shown tab of its place.
fn show_identify_results(app: &mut EpanetApp) {
    app.prefs.hide_identify = false;
    app.prefs.docks.activate(crate::dock::Pane::Identify);
}

/// Turns the Identify tool on, with its results panel open.
pub(crate) fn start_identify(app: &mut EpanetApp) {
    app.set_tool(crate::app::Tool::Identify);
    show_identify_results(app);
}

pub(crate) fn identify_pane(app: &mut EpanetApp, ui: &mut Ui) {
    take_answers(&mut app.layers);
    let red = Color32::from_rgb(0xc0, 0x39, 0x2b);
    let mut clear = false;
    // the feature to add to the network as a pipe, or all of them
    let mut add_pipe = None;
    let mut add_all = false;
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let map_layers = &mut app.prefs.map_layers;
            let Some(found) = app.layers.identified.as_mut() else {
                ui.label(
                    RichText::new(crate::i18n::tr(
                        "Turn on Map > Identify and click on the map to see the features of the map layers there.",
                    ))
                    .weak(),
                );
                return;
            };
            ui.horizontal(|ui| {
                if found.waiting > 0 {
                    ui.spinner();
                    ui.label(crate::i18n::tr("Asking the map layers…"));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    clear = ui.button(crate::i18n::tr("Clear")).clicked();
                    let lines = found
                        .features
                        .iter()
                        .filter(|f| f.shape.iter().any(|p| p.len() >= 2))
                        .count();
                    if lines >= 2 {
                        add_all = ui
                            .button(crate::i18n::tr("Add All as Pipes"))
                            .on_hover_text(crate::i18n::trf(
                                "Add the {} lines found to the network as pipes, joined where their ends meet",
                                &[&lines],
                            ))
                            .clicked();
                    }
                });
            });
            for e in &found.errors {
                ui.add(egui::Label::new(RichText::new(e).color(red).small()).wrap());
            }
            if found.waiting == 0 && found.features.is_empty() && found.errors.is_empty() {
                ui.label(RichText::new(crate::i18n::tr("No features here.")).weak());
            }
            egui::ScrollArea::vertical()
                .id_salt("identify_list")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // the features' layers, each with the map layer it is of
                    let mut layers: Vec<(&str, usize)> = Vec::new();
                    for f in &found.features {
                        if !layers.contains(&(f.layer.as_str(), f.rank)) {
                            layers.push((&f.layer, f.rank));
                        }
                    }
                    let n = map_layers.len();
                    let mut choose = None;
                    for (layer, rank) in layers {
                        let id = ui.make_persistent_id(("identify_layer", layer, rank));
                        egui::collapsing_header::CollapsingState::load_with_default_open(
                            ui.ctx(),
                            id,
                            true,
                        )
                        .show_header(ui, |ui| {
                            // the map layer shown or not, as in the Map Layers panel
                            if let Some(l) = n
                                .checked_sub(rank + 1)
                                .and_then(|k| map_layers.get_mut(k))
                            {
                                ui.add(crate::widgets::Checkbox::new(&mut l.visible, ""))
                                    .on_hover_text(crate::i18n::tr("Show the layer on the map"));
                            }
                            ui.label(RichText::new(layer).strong());
                        })
                        .body(|ui| {
                                for (k, f) in found.features.iter().enumerate() {
                                    if f.layer != layer || f.rank != rank {
                                        continue;
                                    }
                                    let on = found.chosen == Some(k);
                                    let title = if on {
                                        RichText::new(&f.name)
                                            .color(ui.visuals().selection.stroke.color)
                                    } else {
                                        RichText::new(&f.name)
                                    };
                                    let r = egui::CollapsingHeader::new(title)
                                        .id_salt(("identify_feature", found.id, k))
                                        .default_open(on)
                                        .show(ui, |ui| {
                                            if f.shape.iter().any(|p| p.len() >= 2)
                                                && ui
                                                    .button(crate::i18n::tr("Add as Pipe"))
                                                    .on_hover_text(crate::i18n::tr(
                                                        "Add this line to the network as a pipe, with junctions at its ends (or the nodes already there)",
                                                    ))
                                                    .clicked()
                                            {
                                                add_pipe = Some(k);
                                            }
                                            egui::Grid::new(("identify_fields", found.id, k))
                                                .num_columns(2)
                                                .striped(true)
                                                .spacing([12.0, 4.0])
                                                .show(ui, |ui| {
                                                    for (key, value) in &f.fields {
                                                        ui.label(RichText::new(key).weak());
                                                        ui.add(
                                                            egui::Label::new(value)
                                                                .wrap()
                                                                .selectable(true),
                                                        );
                                                        ui.end_row();
                                                    }
                                                });
                                        });
                                    if r.header_response.clicked() {
                                        choose = Some(k);
                                    }
                                }
                            });
                    }
                    if choose.is_some() {
                        found.chosen = choose;
                        found.picked = true;
                    }
                });
        });
    if clear {
        app.layers.identified = None;
    }
    if let Some(f) = add_pipe.and_then(|k| app.layers.identified.as_ref()?.features.get(k)) {
        let parts = feature_lines(app, f);
        add_as_pipe(app, parts);
    } else if add_all && let Some(found) = app.layers.identified.as_ref() {
        // the layers turned off are left out, as on the map
        let n = app.prefs.map_layers.len();
        let parts: Vec<Vec<[f64; 2]>> = found
            .features
            .iter()
            .filter(|f| {
                n.checked_sub(f.rank + 1)
                    .and_then(|k| app.prefs.map_layers.get(k))
                    .is_none_or(|l| l.visible)
            })
            .flat_map(|f| feature_lines(app, f))
            .collect();
        add_as_pipe(app, parts);
    }
}

/// A feature's lines in map coordinates (a web layer's are in Web Mercator).
fn feature_lines(app: &EpanetApp, f: &Feature) -> Vec<Vec<[f64; 2]>> {
    if f.world {
        return f.shape.clone();
    }
    let Ok(geo) = crate::basemap::geo_ref(app) else {
        return Vec::new();
    };
    f.shape
        .iter()
        .map(|part| {
            part.iter()
                .filter_map(|&p| geo.lonlat_to(Geo::WebMercator.to_lonlat(p)?))
                .collect()
        })
        .collect()
}

/// Adds lines to the network as pipes (one undo step): their inner points
/// become the pipes' vertices, their ends join the nodes within a few pixels
/// or new junctions, and the lengths are measured along them.
fn add_as_pipe(app: &mut EpanetApp, parts: Vec<Vec<[f64; 2]>>) {
    use crate::import::{BuildOptions, InLink, MapUnits};
    let links: Vec<InLink> = parts
        .into_iter()
        .filter(|p| p.len() >= 2)
        .map(|points| InLink {
            points,
            ..Default::default()
        })
        .collect();
    if links.is_empty() {
        app.status = crate::i18n::tr("The feature has no line to add").to_string();
        return;
    }
    let units = MapUnits::of_project(&app.net);
    let snap = 8.0 / app.view.scale * units.meters_per_unit();
    let opt = BuildOptions {
        units,
        snap_m: snap,
        compute_lengths: true,
    };
    app.checkpoint();
    let setup = app.setup.clone();
    let sum = crate::import::build(&mut app.net, &setup, &[], &links, &opt);
    app.touch();
    app.results = None;
    app.status = if sum.links_added == 0 {
        crate::i18n::tr("No pipe was added: the line's ends are the same node").to_string()
    } else {
        crate::i18n::trf(
            "Added {} pipes and {} junctions",
            &[&sum.links_added, &sum.nodes_added],
        )
    };
}

/// The point Identify asked about, and the feature chosen outlined.
fn draw_identified(app: &mut EpanetApp, painter: &egui::Painter, rect: Rect) {
    let accent = Color32::from_rgb(0xff, 0x2d, 0x55);
    // the box being dragged
    if let Some((a, b)) = app.layers.dragging {
        let r = Rect::from_two_pos(a, b);
        painter.rect(
            r,
            0.0,
            accent.gamma_multiply(0.08),
            egui::Stroke::new(1.5, accent),
            egui::StrokeKind::Middle,
        );
    }
    let Some(found) = &app.layers.identified else {
        return;
    };
    // a box selection: all it found, lightly, and the box
    if let Some(b) = found.boxed {
        let light = accent.gamma_multiply(0.55);
        for f in found.features.iter().filter(|f| f.world) {
            for part in &f.shape {
                crate::dxf_layer::draw_outline(&app.view, painter, rect, part, light);
            }
        }
        let r = Rect::from_two_pos(
            app.view.to_screen(rect, [b[0], b[1]]),
            app.view.to_screen(rect, [b[2], b[3]]),
        );
        painter.rect_stroke(
            r,
            0.0,
            egui::Stroke::new(1.0, accent.gamma_multiply(0.6)),
            egui::StrokeKind::Middle,
        );
    }
    // not outlined while its map layer is turned off
    let n = app.prefs.map_layers.len();
    let chosen = found
        .chosen
        .and_then(|k| found.features.get(k))
        .filter(|f| {
            n.checked_sub(f.rank + 1)
                .and_then(|k| app.prefs.map_layers.get(k))
                .is_none_or(|l| l.visible)
        });
    if let Some(f) = chosen.filter(|f| f.world) {
        for part in &f.shape {
            crate::dxf_layer::draw_outline(&app.view, painter, rect, part, accent);
        }
    } else if let Some(f) = chosen
        && !f.shape.is_empty()
        && let Ok(geo) = crate::basemap::geo_ref(app)
    {
        let to_screen = |p: &[f64; 2]| {
            Geo::WebMercator
                .to_lonlat(*p)
                .and_then(|ll| geo.lonlat_to(ll))
                .map(|w| app.view.to_screen(rect, w))
        };
        let stroke = egui::Stroke::new(2.5, accent);
        for part in &f.shape {
            let pts: Vec<Pos2> = part.iter().filter_map(to_screen).collect();
            match pts.len() {
                0 => {}
                1 => {
                    painter.circle(pts[0], 6.0, accent.gamma_multiply(0.3), stroke);
                }
                _ if f.closed => {
                    painter.add(Shape::closed_line(pts, stroke));
                }
                _ => {
                    painter.add(Shape::line(pts, stroke));
                }
            }
        }
    }
    // the point clicked
    if found.boxed.is_none() {
        let c = app.view.to_screen(rect, found.at);
        let s = egui::Stroke::new(2.0, accent);
        painter.line_segment([c - vec2(7.0, 0.0), c + vec2(7.0, 0.0)], s);
        painter.line_segment([c - vec2(0.0, 7.0), c + vec2(0.0, 7.0)], s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example services are https addresses of their kind, and choosing
    /// one in the Add Layer window fills in its address and kind.
    #[test]
    fn zoom_to_layer_shows_an_arcgis_layer() {
        use eframe::App as _;
        let (ctx, mut app) = crate::msx::tests::new_app();
        app.dialog = crate::app::Dialog::None;
        let c = parse_arcgis(ARCGIS, "https://e.example/arcgis/rest/services/X/MapServer").unwrap();
        let st = Adding {
            checked: vec![true, false, false],
            name: c.title.clone(),
            caps: Some(c),
            ..Default::default()
        };
        let l = chosen(&st).remove(0);
        assert_eq!(l.min_scale, 10000.0);
        app.prefs.map_layers.push(l);
        // a project with nothing placed: longitude and latitude
        assert_eq!(crate::basemap::crs_def(&app).as_deref(), Some("EPSG:4326"));
        let mut f = eframe::Frame::_new_kittest();
        let mut zoomed = None;
        for k in 0..12 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1400.0, 900.0))),
                time: Some(k as f64 * 0.2),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.logic(ui.ctx(), &mut f);
                app.ui(ui, &mut f);
            });
            out.textures_delta.clear();
            if k == 3 {
                let b = layer_bounds(&app.prefs.map_layers[0], crate::basemap::geo_ref(&app).ok())
                    .expect("Zoom to Layer");
                crate::dxf_layer::zoom_to(&mut app, b);
                zoomed = Some(b);
            }
        }
        // the view is the layer's extent with a margin of 5%, not degrees more
        let b = zoomed.unwrap();
        let rect = app.export.map_rect.unwrap();
        let [x0, y0] = app.view.to_world(rect, rect.left_bottom());
        let [x1, y1] = app.view.to_world(rect, rect.right_top());
        assert!(x0 > b[0] - 0.5 && x1 < b[2] + 0.5 || y0 > b[1] - 0.5 && y1 < b[3] + 0.5);
        // and its picture is asked for
        let asked: Vec<_> = app
            .layers
            .views
            .values()
            .filter_map(|v| v.loading.as_ref())
            .collect();
        assert_eq!(asked.len(), 1);
        assert!(asked[0].2.contains("/export?"));
        // too far out for its minScale (1:10,000)
        assert!(map_scale(&app, 1.0).unwrap() > 10000.0);
    }

    #[test]
    fn the_example_services_fill_the_add_layer_window() {
        for (name, service, url) in EXAMPLES {
            assert!(url.starts_with("https://"), "{name}");
            if let Some(s) = guess_service(url) {
                assert_eq!(s, service, "{name}");
            }
            if service == Service::ArcGis {
                assert!(url.ends_with("/MapServer"), "{name}");
            }
        }
        let (ctx, mut app) = crate::msx::tests::new_app();
        let run = |app: &mut EpanetApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                dialog(app, ui);
            });
            out.textures_delta.clear();
            out
        };
        let text_at = |out: &egui::FullOutput, want: &str| {
            out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == want => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
        };
        let out = run(&mut app, Vec::new());
        // the list (its "…", with no addresses used before) opens on a
        // click, and its first item is chosen
        let c = text_at(&out, "…").expect("the examples list");
        let click = |pos: Pos2| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        run(&mut app, click(c));
        let out = run(&mut app, Vec::new());
        let first = text_at(&out, EXAMPLES[0].0).expect("the examples listed");
        run(&mut app, click(first));
        assert_eq!(app.layers.adding.url, EXAMPLES[0].2);
        assert_eq!(app.layers.adding.service, Service::Wms);
    }

    /// A box selects the DXF lines in or across it (not those outside), and
    /// all of them become pipes joined where their ends meet.
    #[test]
    fn a_box_selects_lines_that_become_pipes() {
        let ctx = egui::Context::default();
        let mut app = EpanetApp::new(&eframe::CreationContext::_new_kittest(ctx));
        let lines = vec![
            vec![[0.0, 0.0], [10.0, 0.0]],
            vec![[10.0, 0.0], [20.0, 5.0], [30.0, 0.0]],
            vec![[500.0, 500.0], [510.0, 500.0]],
        ];
        app.prefs.map_layers.push(MapLayer {
            name: "PIPES".into(),
            service: Service::Dxf,
            lines: Lines(Arc::new(LineSet::new(lines, Vec::new()))),
            ..Default::default()
        });
        app.view.scale = 1.0;
        app.view.center = [0.0, 0.0];
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1000.0));
        // map (-5, -10) .. (15, 10): the first line in it, the second across
        let a = app.view.to_screen(rect, [-5.0, 10.0]);
        let b = app.view.to_screen(rect, [15.0, -10.0]);
        identify_box(&mut app, rect, a, b);
        let found = app.layers.identified.as_ref().unwrap();
        assert_eq!(found.features.len(), 2);
        assert!(found.boxed.is_some());
        let parts: Vec<_> = found
            .features
            .iter()
            .flat_map(|f| feature_lines(&app, f))
            .collect();
        add_as_pipe(&mut app, parts);
        assert_eq!((app.net.nodes.len(), app.net.links.len()), (3, 2));
    }

    /// A line found by Identify becomes a pipe: its inner points vertices,
    /// one end on the junction already there, the other a new junction.
    #[test]
    fn adds_a_found_line_as_a_pipe() {
        let ctx = egui::Context::default();
        let mut app = EpanetApp::new(&eframe::CreationContext::_new_kittest(ctx));
        let setup = app.setup.clone();
        setup.add_node(&mut app.net, eui_core::NodeKind::Junction, [0.0, 0.0]);
        app.view.scale = 1.0;
        add_as_pipe(&mut app, vec![vec![[2.0, 1.0], [50.0, 0.0], [100.0, 0.0]]]);
        let net = &app.net;
        assert_eq!((net.nodes.len(), net.links.len()), (2, 1));
        let (a, b) = net.link_ends(&net.links[0]).unwrap();
        assert_eq!((a, b), (0, 1));
        assert_eq!(net.links[0].vertices, vec![[50.0, 0.0]]);
        assert!(app.dirty);
        assert_eq!(app.status, "Added 1 pipes and 1 junctions");
    }

    const ARCGIS: &str = r#"{"currentVersion":10.91,"mapName":"ΤΕΜΑΧΙΑ","layers":[
        {"id":0,"name":"ΤΕΜΑΧΙΑ","parentLayerId":-1,"defaultVisibility":true,"minScale":10000,"maxScale":0},
        {"id":1,"name":"ΦΥΛΛΑ_ΣΧΕΔΙΑ","parentLayerId":-1,"defaultVisibility":false,"subLayerIds":[2]},
        {"id":2,"name":"Cassini_1_5000","parentLayerId":1,"defaultVisibility":false}],
        "spatialReference":{"wkid":102100,"latestWkid":3857},
        "fullExtent":{"xmin":3587385.316,"ymin":3713355.151,"xmax":3858125.603,"ymax":4266145.364,
          "spatialReference":{"wkid":102100,"latestWkid":3857}}}"#;

    const WMS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<WMS_Capabilities version="1.3.0" xmlns="http://www.opengis.net/wms"
  xmlns:xlink="http://www.w3.org/1999/xlink">
  <Service><Name>WMS</Name><Title>Cadastral Map</Title></Service>
  <Capability>
    <Request><GetMap><Format>image/png</Format><DCPType><HTTP><Get>
      <OnlineResource xlink:type="simple" xlink:href="https://maps.example.org/wms?map=x&amp;"/>
    </Get></HTTP></DCPType></GetMap></Request>
    <Layer><Title>Everything</Title><CRS>EPSG:4326</CRS><CRS>EPSG:3857</CRS>
      <Layer><Name>parcels</Name><Title>Parcels</Title></Layer>
      <Layer><Name>roads</Name><Title>Roads</Title></Layer>
    </Layer>
  </Capability>
</WMS_Capabilities>"#;

    #[test]
    fn reads_an_arcgis_map_service() {
        let url =
            "https://e.example/arcgis/rest/services/National/CadastralMap_GR/MapServer?f=pjson";
        assert_eq!(guess_service(url), Some(Service::ArcGis));
        assert_eq!(
            caps_url(Service::ArcGis, url),
            "https://e.example/arcgis/rest/services/National/CadastralMap_GR/MapServer?f=json"
        );
        let c = parse_arcgis(ARCGIS, url).unwrap();
        assert_eq!(c.title, "ΤΕΜΑΧΙΑ");
        // the service's extent (Web Mercator, Esri's 102100), in degrees,
        // for Zoom to Layer: Cyprus
        let e = c.layers[0].extent.expect("an extent");
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        assert!(near(e[0], 32.226) && near(e[1], 31.619), "{e:?}");
        assert!(near(e[2], 34.658) && near(e[3], 35.749), "{e:?}");
        assert!(c.layers.iter().all(|l| l.extent == Some(e)));
        assert_eq!(c.layers.len(), 3);
        assert_eq!((c.layers[2].depth, c.layers[0].default), (1, true));
        let mut st = Adding {
            checked: c.layers.iter().map(|l| l.default).collect(),
            name: c.title.clone(),
            caps: Some(c),
            ..Default::default()
        };
        // a group chosen with one of its layers, and a layer by itself: each
        // its own layer, in the group named
        st.checked = vec![true, true, true];
        let all = chosen(&st);
        let names: Vec<_> = all
            .iter()
            .map(|l| (l.name.as_str(), l.layers.clone()))
            .collect();
        assert_eq!(
            names,
            [
                ("ΤΕΜΑΧΙΑ", vec!["0".to_string()]),
                ("Cassini_1_5000", vec!["2".to_string()])
            ]
        );
        assert!(all.iter().all(|l| l.group == "ΤΕΜΑΧΙΑ"));
        // the group alone: the group, showing all its layers
        st.checked = vec![false, true, false];
        assert_eq!(chosen(&st)[0].layers, ["1"]);
        st.checked = vec![true, false, false];
        let l = chosen(&st).remove(0);
        assert_eq!(l.layers, ["0"]);
        let u = l.image_url([1.0, 2.0, 3.0, 4.0], 800, 600);
        assert!(
            u.starts_with(
                "https://e.example/arcgis/rest/services/National/CadastralMap_GR/MapServer/export?bbox=1,2,3,4&bboxSR=3857&imageSR=3857&size=800,600"
            ),
            "{u}"
        );
        assert!(u.ends_with("&layers=show:0"), "{u}");
        assert!(
            parse_arcgis(r#"{"error":{"code":499,"message":"Token Required"}}"#, url)
                .unwrap_err()
                .contains("Token")
        );
    }

    #[test]
    fn reads_a_wms() {
        let url = "https://maps.example.org/wms?map=x&SERVICE=WMS&REQUEST=GetCapabilities";
        assert_eq!(guess_service(url), Some(Service::Wms));
        assert_eq!(
            caps_url(Service::Wms, url),
            "https://maps.example.org/wms?map=x&SERVICE=WMS&REQUEST=GetCapabilities"
        );
        let c = parse_wms(WMS, url).unwrap();
        assert_eq!(
            (c.title.as_str(), c.version.as_str()),
            ("Cadastral Map", "1.3.0")
        );
        assert_eq!(c.crs, "EPSG:3857");
        assert_eq!(c.url, "https://maps.example.org/wms?map=x&");
        assert_eq!(c.layers.len(), 3);
        assert!(c.layers[0].name.is_empty() && c.layers[1].depth == 1);
        // nothing chosen: nothing to add
        let mut st = Adding {
            checked: vec![false; 3],
            caps: Some(c),
            ..Default::default()
        };
        assert!(chosen(&st).is_empty());
        st.checked[2] = true;
        st.name = "Base".into();
        let l = chosen(&st).remove(0);
        assert_eq!(
            (l.name.as_str(), l.group.as_str(), l.layers.clone()),
            ("Roads", "Base", vec!["roads".to_string()])
        );
        let u = l.image_url([1.0, 2.0, 3.0, 4.0], 10, 20);
        assert_eq!(
            u,
            "https://maps.example.org/wms?map=x&SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS=roads\
             &STYLES=&FORMAT=image%2Fpng&TRANSPARENT=TRUE&WIDTH=10&HEIGHT=20&CRS=EPSG%3A3857&BBOX=1,2,3,4"
        );
        // longitude/latitude only: latitude first in WMS 1.3.0, not in 1.1.1
        let xml = WMS.replace("<CRS>EPSG:3857</CRS>", "");
        let mut l = parse_wms(&xml, url)
            .map(|c| MapLayer {
                crs: c.crs,
                url: c.url,
                version: c.version,
                layers: vec!["roads".into()],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(l.crs, "EPSG:4326");
        assert!(
            l.image_url([30.0, 35.0, 31.0, 36.0], 10, 10)
                .ends_with("&BBOX=35,30,36,31")
        );
        l.version = "1.1.1".into();
        let u = l.image_url([30.0, 35.0, 31.0, 36.0], 10, 10);
        assert!(
            u.contains("&SRS=EPSG%3A4326") && u.ends_with("&BBOX=30,35,31,36"),
            "{u}"
        );
        // a service that answers with an error
        let err = r#"<ServiceExceptionReport><ServiceException>Bad request</ServiceException></ServiceExceptionReport>"#;
        assert_eq!(parse_wms(err, url).unwrap_err(), "Bad request");
    }

    #[test]
    fn reads_wms_1_1_capabilities_with_a_doctype() {
        // as gis.ktimanet.gr answers: a DOCTYPE, and Web Mercator only as EPSG:900913
        let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?>
<!DOCTYPE WMT_MS_Capabilities SYSTEM "http://schemas.opengis.net/wms/1.1.0/capabilities_1_1_0.dtd" >
<WMT_MS_Capabilities version="1.1.0">
  <Service><Name>KTIMATOLOGIO</Name><Title>BASEMAP</Title></Service>
  <Capability>
    <Request><GetMap><Format>image/png</Format></GetMap></Request>
    <Layer><Title>BASEMAP</Title>
      <SRS>EPSG:4326</SRS><SRS>EPSG:2100</SRS><SRS>EPSG:900913</SRS>
      <Layer queryable="1"><Name>BASEMAP</Name><Title>BASEMAP</Title></Layer>
    </Layer>
  </Capability>
</WMT_MS_Capabilities>"#;
        let c = parse_wms(xml, "https://gis.ktimanet.gr/wms/wmsopen/wmsserver.aspx").unwrap();
        assert_eq!(c.version, "1.1.0");
        assert_eq!(c.crs, "EPSG:4326");
        assert!(c.layers.iter().any(|l| l.name == "BASEMAP"));
    }

    /// A WMS layer's extent comes from WMS 1.3's EX_GeographicBoundingBox or
    /// 1.1's LatLonBoundingBox (inner layers take their parent's), goes with
    /// the layer added, and turns into map coordinates for Zoom to Layer.
    #[test]
    fn wms_layers_keep_their_extent() {
        let v13 = r#"<WMS_Capabilities version="1.3.0"><Capability>
  <Request><GetMap><Format>image/png</Format></GetMap></Request>
  <Layer><Title>All</Title><CRS>EPSG:3857</CRS>
    <EX_GeographicBoundingBox><westBoundLongitude>19.3</westBoundLongitude>
      <eastBoundLongitude>29.7</eastBoundLongitude><southBoundLatitude>34.8</southBoundLatitude>
      <northBoundLatitude>41.8</northBoundLatitude></EX_GeographicBoundingBox>
    <Layer><Name>roads</Name><Title>Roads</Title></Layer>
  </Layer></Capability></WMS_Capabilities>"#;
        let c = parse_wms(v13, "https://w.example/wms").unwrap();
        let roads = c.layers.iter().find(|l| l.name == "roads").unwrap();
        assert_eq!(roads.extent, Some([19.3, 34.8, 29.7, 41.8]));
        let v11 = r#"<WMT_MS_Capabilities version="1.1.1"><Capability>
  <Request><GetMap><Format>image/png</Format></GetMap></Request>
  <Layer><Title>B</Title><SRS>EPSG:4326</SRS>
    <Layer><Name>B</Name><Title>B</Title>
      <LatLonBoundingBox minx="20" miny="35" maxx="28" maxy="41"/></Layer>
  </Layer></Capability></WMT_MS_Capabilities>"#;
        let c = parse_wms(v11, "https://w.example/wms").unwrap();
        let mut st = Adding {
            checked: c.layers.iter().map(|l| !l.name.is_empty()).collect(),
            caps: Some(c),
            ..Default::default()
        };
        st.name = "G".into();
        let added = chosen(&st);
        assert_eq!(added[0].extent, Some([20.0, 35.0, 28.0, 41.0]));
        let b = layer_bounds(&added[0], Some(&Geo::WebMercator)).unwrap();
        let [x0, y0] = Geo::WebMercator.lonlat_to([20.0, 35.0]).unwrap();
        let [x1, y1] = Geo::WebMercator.lonlat_to([28.0, 41.0]).unwrap();
        for (a, e) in b.iter().zip([x0, y0, x1, y1]) {
            assert!((a - e).abs() < 1e-6, "{b:?}");
        }
        // without a coordinate system there is nowhere to zoom to
        assert_eq!(layer_bounds(&added[0], None), None);
    }

    #[test]
    fn asks_for_the_area_in_view() {
        let view = crate::map::MapView::default();
        let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0));
        let geo = Geo::WebMercator;
        let (b, w, h) = wanted_area(&geo, &view, rect, 1.0, true).unwrap();
        assert_eq!((w, h), (800, 600));
        assert!(((b[2] - b[0]) / (b[3] - b[1]) - 800.0 / 600.0).abs() < 1e-6);
        // a sharp screen: no more than the largest picture
        let (_, w, h) = wanted_area(&geo, &view, rect, 4.0, true).unwrap();
        assert!(w <= 2048 && h <= 2048 && w > h, "{w} {h}");
        // a picture lands where it was asked for
        let mesh = picture_mesh(
            &geo,
            &view,
            rect,
            b,
            true,
            egui::TextureId::default(),
            Color32::WHITE,
        )
        .unwrap();
        let first = mesh.vertices.first().unwrap().pos;
        let last = mesh.vertices.last().unwrap().pos;
        assert!(
            first.x <= 1.0 && first.y <= 1.0 && last.x >= 799.0 && last.y >= 599.0,
            "{first:?} {last:?}"
        );
    }

    #[test]
    fn identify_asks_and_reads_the_answers() {
        let arcgis = MapLayer {
            service: Service::ArcGis,
            url: "https://x/arcgis/rest/services/A/MapServer".into(),
            layers: vec!["0".into()],
            ..Default::default()
        };
        let u = arcgis.identify_url([0.0, 0.0, 100.0, 50.0], 200, 100, [10.0, 20.0], [20, 60]);
        assert!(
            u.starts_with("https://x/arcgis/rest/services/A/MapServer/identify?geometry=10,20"),
            "{u}"
        );
        assert!(
            u.contains("&layers=visible:0&")
                && u.contains("&mapExtent=0,0,100,50&imageDisplay=200,100,96"),
            "{u}"
        );
        let wms = MapLayer {
            url: "https://m/wms?".into(),
            layers: vec!["roads".into()],
            info_format: "application/geojson".into(),
            ..Default::default()
        };
        let u = wms.identify_url([0.0, 0.0, 100.0, 50.0], 200, 100, [10.0, 20.0], [20, 60]);
        assert!(
            u.contains("REQUEST=GetFeatureInfo") && !u.contains("GetMap"),
            "{u}"
        );
        assert!(
            u.ends_with(
                "&QUERY_LAYERS=roads&INFO_FORMAT=application%2Fgeojson&FEATURE_COUNT=20&I=20&J=60"
            ),
            "{u}"
        );

        // ArcGIS: each result with its layer, name, fields and outline
        let answer = r#"{"results":[{"layerId":0,"layerName":"ΤΕΜΑΧΙΑ","value":"123",
            "attributes":{"ΑΡ_ΤΕΜΑΧΙΟΥ":"123","ΕΜΒΑΔΟΝ":"542.5"},
            "geometry":{"rings":[[[0,0],[10,0],[10,10],[0,0]]]}}]}"#;
        let f = parse_identify("x", answer).unwrap();
        assert_eq!(
            (f[0].layer.as_str(), f[0].name.as_str()),
            ("ΤΕΜΑΧΙΑ", "123")
        );
        assert_eq!(f[0].fields.len(), 2);
        assert!(f[0].closed && f[0].shape[0].len() == 4);
        // GeoJSON
        let answer = r#"{"type":"FeatureCollection","features":[{"id":"roads.7","properties":{"name":"Main St","lanes":2}}]}"#;
        let f = parse_identify("Roads", answer).unwrap();
        assert_eq!(
            (f[0].name.as_str(), f[0].fields[1].1.as_str()),
            ("roads.7", "Main St")
        );
        // text or HTML: one field
        let f = parse_identify("Roads", "<html><body><b>name</b> = Main St</body></html>").unwrap();
        assert_eq!(f[0].fields[0].1, "name = Main St");
        assert!(parse_identify("Roads", "  ").unwrap().is_empty());
        // errors
        let err = r#"<ServiceExceptionReport><ServiceException>Layer not queryable</ServiceException></ServiceExceptionReport>"#;
        assert_eq!(
            parse_identify("Roads", err).unwrap_err(),
            "Layer not queryable"
        );
        assert!(parse_identify("x", r#"{"error":{"message":"Invalid"}}"#).is_err());
    }

    #[test]
    fn suggests_a_group_name_from_the_address() {
        let caps = |service, url: &str, title: &str| Caps {
            service,
            url: url.into(),
            title: title.into(),
            ..Default::default()
        };
        let arcgis = caps(
            Service::ArcGis,
            "https://eservices.dls.moi.gov.cy/arcgis/rest/services/National/CadastralMap_GR/MapServer",
            "ΤΕΜΑΧΙΑ",
        );
        assert_eq!(suggested_group(&arcgis), "Cadastral Map GR");
        let wms = caps(
            Service::Wms,
            "https://maps.example.org/geoserver/water_networks/wms?",
            "Water Networks of Cyprus",
        );
        assert_eq!(suggested_group(&wms), "Water Networks of Cyprus");
        let plain = caps(
            Service::Wms,
            "https://maps.example.org/geoserver/water_networks/wms?",
            "WMS",
        );
        assert_eq!(suggested_group(&plain), "water networks");
        let bare = caps(Service::Wms, "https://maps.example.org/wms", "");
        assert_eq!(suggested_group(&bare), "maps.example.org");
        assert_eq!(pretty("WaterNetworks-2024_v2"), "Water Networks 2024 v2");
    }

    /// The panel's Add Layer button opens the Add Layer window.
    #[test]
    fn the_panel_adds_layers() {
        let ctx = egui::Context::default();
        let mut app = EpanetApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let run = |app: &mut EpanetApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 600.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| pane(app, ui));
            out.textures_delta.clear();
            out.shapes.iter().find_map(|c| match &c.shape {
                Shape::Text(t) if t.galley.text() == "Add Layer" => {
                    // in the button's text colour, not white on the light button
                    let glyph = t.galley.rows[0].visuals.mesh.vertices[0].color;
                    assert_ne!(glyph, Color32::WHITE);
                    Some(t.visual_bounding_rect())
                }
                _ => None,
            })
        };
        let at = run(&mut app, vec![]).expect("Add Layer drawn").center();
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(&mut app, vec![egui::Event::PointerMoved(at)]);
        run(&mut app, vec![click(true)]);
        run(&mut app, vec![click(false)]);
        assert_eq!(app.dialog, crate::app::Dialog::AddLayer);
    }

    /// A layer and a group are renamed in the panel: double-click, type, Enter.
    #[test]
    fn layers_and_groups_are_renamed() {
        let ctx = egui::Context::default();
        let mut app = EpanetApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        for name in ["Parcels", "Roads"] {
            app.prefs.map_layers.push(MapLayer {
                name: name.into(),
                group: "Cadastre".into(),
                url: "https://x/MapServer".into(),
                service: Service::ArcGis,
                layers: vec![name.into()],
                ..Default::default()
            });
        }
        // time goes on, so that two renames are not one long click series
        let time = std::cell::Cell::new(0.0);
        let run = |app: &mut EpanetApp, events: Vec<egui::Event>| {
            time.set(time.get() + 0.1);
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 600.0))),
                events,
                time: Some(time.get()),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| pane(app, ui));
            out.textures_delta.clear();
            out.shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    Shape::Text(t) => Some((t.galley.text().to_string(), t.visual_bounding_rect())),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let click = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let rename = |app: &mut EpanetApp, from: &str, to: &str| {
            let t = run(app, vec![]);
            let at = t.iter().find(|x| x.0 == from).unwrap().1.center();
            run(app, vec![egui::Event::PointerMoved(at)]);
            for _ in 0..2 {
                run(app, vec![click(at, true)]);
                run(app, vec![click(at, false)]);
            }
            run(app, vec![]);
            run(
                app,
                vec![
                    egui::Event::Key {
                        key: egui::Key::A,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::COMMAND,
                    },
                    egui::Event::Text(to.into()),
                ],
            );
            run(
                app,
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
            );
            run(app, vec![]);
        };
        rename(&mut app, "Roads", "Streets");
        assert_eq!(app.prefs.map_layers[1].name, "Streets");
        rename(&mut app, "Cadastre", "Land Registry");
        assert!(
            app.prefs
                .map_layers
                .iter()
                .all(|l| l.group == "Land Registry")
        );
        let t = run(&mut app, vec![]);
        assert!(t.iter().any(|x| x.0 == "Land Registry"));
    }

    #[test]
    fn encodes_query_values() {
        assert_eq!(encode("a b,ΤΕΜ:1"), "a%20b,%CE%A4%CE%95%CE%9C%3A1");
        assert_eq!(
            without_params(
                "https://x/wms?Service=WMS&map=1&request=GetMap",
                &["service", "request"]
            ),
            "https://x/wms?map=1"
        );
        assert_eq!(with_query("https://x/wms"), "https://x/wms?");
    }
}
