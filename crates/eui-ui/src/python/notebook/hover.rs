//! The pointer over a figure of the notebook: over one of its axes it shows
//! where it is in the axes' units, and the value of the nearest point of its
//! lines, scatters and bars (marked on the figure), from what Python sent
//! with the figure's picture (`_axes_data` in python_runner.py).

use egui::{Color32, Pos2, Rect, Stroke, Ui, pos2, vec2};
use serde::Deserialize;

/// How near the pointer a point is picked, in points of the screen.
const NEAR: f32 = 16.0;

/// An axes of a figure.
#[derive(Debug, Clone, Deserialize)]
pub(super) struct Axes {
    /// Its place in the figure's picture: left, top, right, bottom, from 0
    /// to 1 from its top left.
    rect: [f32; 4],
    xlim: [f64; 2],
    ylim: [f64; 2],
    #[serde(default)]
    xlog: bool,
    #[serde(default)]
    ylog: bool,
    #[serde(default)]
    xlabel: String,
    #[serde(default)]
    ylabel: String,
    #[serde(default)]
    plots: Vec<Plot>,
}

/// A line, scatter or bars of an axes: its points, in the axes' units.
#[derive(Debug, Clone, Deserialize)]
pub(super) struct Plot {
    #[serde(default)]
    label: String,
    #[serde(default)]
    color: String,
    points: Vec<[f64; 2]>,
}

/// Where `v` is between the limits, from 0 to 1 (on a log scale, of its
/// logarithm).
fn fraction(v: f64, lim: [f64; 2], log: bool) -> Option<f64> {
    let (v, a, b) = if log {
        if v <= 0.0 || lim[0] <= 0.0 || lim[1] <= 0.0 {
            return None;
        }
        (v.log10(), lim[0].log10(), lim[1].log10())
    } else {
        (v, lim[0], lim[1])
    };
    (b != a).then(|| (v - a) / (b - a))
}

/// The value at `t` (0 to 1) between the limits.
fn value(t: f64, lim: [f64; 2], log: bool) -> f64 {
    if log && lim[0] > 0.0 && lim[1] > 0.0 {
        let (a, b) = (lim[0].log10(), lim[1].log10());
        10f64.powf(a + t * (b - a))
    } else {
        lim[0] + t * (lim[1] - lim[0])
    }
}

impl Axes {
    /// Its rectangle on the screen, for the figure shown in `image`.
    fn screen(&self, image: Rect) -> Rect {
        let [l, t, r, b] = self.rect;
        Rect::from_min_max(image.lerp_inside(vec2(l, t)), image.lerp_inside(vec2(r, b)))
    }

    /// Where the point `p` is on the screen, the axes being at `r`.
    fn to_screen(&self, r: Rect, p: [f64; 2]) -> Option<Pos2> {
        let fx = fraction(p[0], self.xlim, self.xlog)? as f32;
        let fy = fraction(p[1], self.ylim, self.ylog)? as f32;
        Some(pos2(
            r.left() + fx * r.width(),
            r.bottom() - fy * r.height(),
        ))
    }

    /// How many points each of its plots has.
    #[cfg(test)]
    pub(super) fn sizes(&self) -> Vec<usize> {
        self.plots.iter().map(|p| p.points.len()).collect()
    }

    /// The point at `pos` of the screen, the axes being at `r`.
    fn to_data(&self, r: Rect, pos: Pos2) -> [f64; 2] {
        let fx = ((pos.x - r.left()) / r.width()) as f64;
        let fy = ((r.bottom() - pos.y) / r.height()) as f64;
        [
            value(fx, self.xlim, self.xlog),
            value(fy, self.ylim, self.ylog),
        ]
    }
}

/// A number short enough for the tooltip.
pub(super) fn number(v: f64) -> String {
    let a = v.abs();
    if a != 0.0 && !(1e-3..1e6).contains(&a) {
        return format!("{v:.3e}");
    }
    let decimals = match a {
        a if a >= 1000.0 => 1,
        a if a >= 100.0 => 2,
        a if a >= 1.0 => 3,
        _ => 4,
    };
    let s = format!("{v:.decimals$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// The nearest point to the pointer.
struct Near<'a> {
    axes: &'a Axes,
    plot: &'a Plot,
    point: [f64; 2],
    at: Pos2,
}

/// The pointer over the figure shown as `response` (its picture): over one
/// of `axes`, marks where it is and the nearest point, and shows their
/// values beside it. Returns whether it was over one of them.
pub(super) fn show(ui: &Ui, response: &egui::Response, axes: &[Axes]) -> bool {
    let Some(pos) = response.hover_pos() else {
        return false;
    };
    let over: Vec<(&Axes, Rect)> = axes
        .iter()
        .map(|a| (a, a.screen(response.rect)))
        .filter(|(_, r)| r.is_positive() && r.contains(pos))
        .collect();
    let Some(&(first, first_rect)) = over.first() else {
        return false;
    };
    // of all the axes there (twin axes share their place)
    let mut near: Option<(f32, Near)> = None;
    for &(a, r) in &over {
        let inside = r.expand(2.0);
        for plot in &a.plots {
            for &p in &plot.points {
                let Some(at) = a.to_screen(r, p) else {
                    continue;
                };
                let d = at.distance_sq(pos);
                if d <= NEAR * NEAR
                    && inside.contains(at)
                    && near.as_ref().is_none_or(|(best, _)| d < *best)
                {
                    let n = Near {
                        axes: a,
                        plot,
                        point: p,
                        at,
                    };
                    near = Some((d, n));
                }
            }
        }
    }
    let near = near.map(|(_, n)| n);

    let painter = ui
        .painter()
        .with_clip_rect(first_rect.intersect(ui.clip_rect()));
    let guide = Stroke::new(1.0, ui.visuals().weak_text_color().gamma_multiply(0.7));
    let at = near.as_ref().map_or(pos, |n| n.at);
    painter.vline(at.x, first_rect.y_range(), guide);
    painter.hline(first_rect.x_range(), at.y, guide);
    let color = |p: &Plot| Color32::from_hex(&p.color).unwrap_or(Color32::GRAY);
    if let Some(n) = &near {
        painter.circle(n.at, 5.0, color(n.plot), Stroke::new(1.5, Color32::WHITE));
    }

    let (a, xy, weak) = match &near {
        Some(n) => (n.axes, n.point, false),
        None => (first, first.to_data(first_rect, pos), true),
    };
    let name = |label: &str, axis: &str| {
        if label.trim().is_empty() {
            axis.to_string()
        } else {
            label.trim().to_string()
        }
    };
    egui::Area::new(egui::Id::new("python_notebook_figure_hover"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos + vec2(16.0, 16.0))
        .interactable(false)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                if let Some(n) = &near
                    && !n.plot.label.is_empty()
                {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.5, color(n.plot));
                        ui.strong(&n.plot.label);
                    });
                }
                egui::Grid::new("python_notebook_figure_hover_values")
                    .num_columns(2)
                    .spacing([10.0, 2.0])
                    .show(ui, |ui| {
                        for (label, axis, v) in [(&a.xlabel, "x", xy[0]), (&a.ylabel, "y", xy[1])] {
                            ui.label(egui::RichText::new(name(label, axis)).weak());
                            let text = egui::RichText::new(number(v)).monospace();
                            ui.label(if weak { text.weak() } else { text });
                            ui.end_row();
                        }
                    });
            });
        });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axes(json: &str) -> Axes {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn points_map_to_the_screen_and_back() {
        let a = axes(
            r#"{"rect": [0.1, 0.2, 0.9, 0.8], "xlim": [0, 10], "ylim": [1, 1000],
                "ylog": true, "plots": []}"#,
        );
        let image = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let r = a.screen(image);
        assert_eq!(r, Rect::from_min_max(pos2(10.0, 20.0), pos2(90.0, 80.0)));
        // the middle: 5 on x, 10^1.5 on the log scale of y
        let p = a.to_screen(r, [5.0, 10f64.powf(1.5)]).unwrap();
        assert!((p - pos2(50.0, 50.0)).length() < 1e-3, "{p:?}");
        let back = a.to_data(r, pos2(10.0, 80.0));
        assert!((back[0] - 0.0).abs() < 1e-9 && (back[1] - 1.0).abs() < 1e-9);
        // a point a log scale cannot show
        assert!(a.to_screen(r, [1.0, 0.0]).is_none());
        // inverted limits (as an axis drawn upside down)
        let inv = axes(r#"{"rect": [0, 0, 1, 1], "xlim": [10, 0], "ylim": [0, 1]}"#);
        let p = inv.to_screen(image, [10.0, 0.0]).unwrap();
        assert_eq!(p, pos2(0.0, 100.0));
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(number(0.0), "0");
        assert_eq!(number(42.3), "42.3");
        assert_eq!(number(1.0 / 3.0), "0.3333");
        assert_eq!(number(12345.678), "12345.7");
        assert_eq!(number(-2.5), "-2.5");
        assert_eq!(number(1.5e7), "1.500e7");
        assert_eq!(number(2e-5), "2.000e-5");
    }
}
