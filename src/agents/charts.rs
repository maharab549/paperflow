//! Native chart renderer: draws an LLM-produced chart spec (see prompts::CHART_SPEC_INSTRUCTIONS)
//! into a publication-style PNG with `plotters`. Replaces upstream's exec() of matplotlib code.

use anyhow::{Result, anyhow, bail};
use plotters::coord::Shift;
use plotters::prelude::*;
use plotters::style::text_anchor::{HPos, Pos, VPos};
use serde_json::Value;

const PALETTE: [(u8, u8, u8); 10] = [
    (0x4C, 0x72, 0xB0),
    (0xDD, 0x84, 0x52),
    (0x55, 0xA8, 0x68),
    (0xC4, 0x4E, 0x52),
    (0x81, 0x72, 0xB3),
    (0x93, 0x78, 0x60),
    (0xDA, 0x8B, 0xC3),
    (0x8C, 0x8C, 0x8C),
    (0xCC, 0xB9, 0x74),
    (0x64, 0xB5, 0xCD),
];
const FONT: &str = "sans-serif";
const AXIS: RGBColor = RGBColor(0x33, 0x33, 0x33);
const GRID: RGBColor = RGBColor(0xE3, 0xE3, 0xE3);

fn err<E: std::fmt::Debug>(e: E) -> anyhow::Error {
    anyhow!("render error: {e:?}")
}

fn parse_hex(s: &str) -> Option<RGBColor> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some(RGBColor(p(0)?, p(2)?, p(4)?))
}

fn darker(c: RGBColor, f: f64) -> RGBColor {
    RGBColor((c.0 as f64 * f) as u8, (c.1 as f64 * f) as u8, (c.2 as f64 * f) as u8)
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().trim_end_matches('%').parse().ok(),
        _ => None,
    }
}

fn nums(v: Option<&Value>) -> Vec<Option<f64>> {
    v.and_then(|x| x.as_array()).map(|a| a.iter().map(num).collect()).unwrap_or_default()
}

fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(|x| x.as_array()).map(|a| a.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect()).unwrap_or_default()
}

fn fmt_num(v: f64) -> String {
    let a = v.abs();
    let s = if a >= 1000.0 || (a > 0.0 && (v - v.round()).abs() < 1e-9) {
        format!("{v:.0}")
    } else if a >= 10.0 {
        format!("{v:.1}")
    } else if a >= 0.01 || a == 0.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.1e}")
    };
    if s.contains('.') && !s.contains('e') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

fn fmt_value(v: f64, pattern: Option<&str>) -> String {
    if let Some(p) = pattern {
        let re = regex::Regex::new(r"\{:\.?(\d*)([f%])\}").unwrap();
        if let Some(c) = re.captures(p) {
            let prec: usize = c[1].parse().unwrap_or(1);
            let body = if &c[2] == "%" { format!("{:.*}%", prec, v * 100.0) } else { format!("{v:.prec$}") };
            return re.replace(p, body.as_str()).to_string();
        }
    }
    fmt_num(v)
}

struct Series {
    name: String,
    values: Vec<Option<f64>>,
    x: Vec<Option<f64>>,
    errors: Vec<Option<f64>>,
    color: RGBColor,
    dashed: bool,
    marker: String,
    highlight: bool,
}

struct Panel<'a> {
    v: &'a Value,
    kind: String,
    categories: Vec<String>,
    series: Vec<Series>,
    log_x: bool,
    log_y: bool,
    font: u32,
}

impl<'a> Panel<'a> {
    fn new(v: &'a Value, font: u32) -> Self {
        let kind = v["type"].as_str().unwrap_or("bar").to_lowercase().replace([' ', '-'], "_");
        let kind = match kind.as_str() {
            "bar_chart" | "column" | "barplot" => "bar".to_string(),
            "grouped_bars" | "clustered_bar" | "groupedbar" => "grouped_bar".to_string(),
            "horizontal_bar" | "barh" => "hbar".to_string(),
            "line_chart" | "lineplot" => "line".to_string(),
            "scatter_plot" => "scatter".to_string(),
            "spider" | "radar_chart" => "radar".to_string(),
            other => other.to_string(),
        };
        let series = v["series"]
            .as_array()
            .map(|a| {
                a.iter()
                    .enumerate()
                    .map(|(i, s)| Series {
                        name: s["name"].as_str().unwrap_or("").to_string(),
                        values: nums(s.get("values").or(s.get("y"))),
                        x: nums(s.get("x")),
                        errors: nums(s.get("errors").or(s.get("error"))),
                        color: s["color"].as_str().and_then(parse_hex).unwrap_or_else(|| {
                            let c = PALETTE[i % PALETTE.len()];
                            RGBColor(c.0, c.1, c.2)
                        }),
                        dashed: s["dashed"].as_bool().unwrap_or(false),
                        marker: s["marker"].as_str().unwrap_or("circle").to_lowercase(),
                        highlight: s["highlight"].as_bool().unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Panel {
            v,
            kind,
            categories: strs(v.get("categories").or(v.get("x_categories"))),
            series,
            log_x: v["log_x"].as_bool().unwrap_or(false),
            log_y: v["log_y"].as_bool().unwrap_or(false),
            font,
        }
    }

    fn legend_pos(&self) -> Option<SeriesLabelPosition> {
        Some(match self.v["legend"].as_str().unwrap_or("upper right").to_lowercase().as_str() {
            "none" | "off" | "hidden" => return None,
            "upper left" | "top left" => SeriesLabelPosition::UpperLeft,
            "lower left" | "bottom left" => SeriesLabelPosition::LowerLeft,
            "lower right" | "bottom right" => SeriesLabelPosition::LowerRight,
            "upper middle" | "upper center" | "top" => SeriesLabelPosition::UpperMiddle,
            "lower middle" | "lower center" | "bottom" => SeriesLabelPosition::LowerMiddle,
            _ => SeriesLabelPosition::UpperRight,
        })
    }

    fn range(&self, key: &str) -> Option<(f64, f64)> {
        let a = nums(self.v.get(key));
        match (a.first().copied().flatten(), a.get(1).copied().flatten()) {
            (Some(lo), Some(hi)) if hi > lo => Some((lo, hi)),
            _ => None,
        }
    }
}

fn tf(log: bool, v: f64) -> Option<f64> {
    if log { (v > 0.0).then(|| v.log10()) } else { Some(v) }
}

fn padded(lo: f64, hi: f64, zero_base: bool, top_pad: f64) -> (f64, f64) {
    let (mut lo, mut hi) = (lo, hi);
    if zero_base && lo >= 0.0 {
        lo = 0.0;
    }
    if (hi - lo).abs() < 1e-12 {
        hi = lo + 1.0;
    }
    let span = hi - lo;
    (if zero_base && lo == 0.0 { 0.0 } else { lo - span * 0.06 }, hi + span * top_pad)
}

/// Render the spec into PNG bytes. `aspect` like "16:9".
pub fn render_chart(spec: &Value, aspect: &str) -> Result<Vec<u8>> {
    let (aw, ah) = aspect.split_once(':').and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))).unwrap_or((16.0, 9.0));
    let (w, h) = if aw >= ah { (2000u32, ((2000.0 * ah / aw) as u32).clamp(500, 2400)) } else { (((1400.0 * aw / ah) as u32).clamp(500, 1400), 1400u32) };
    let panels_v: Vec<&Value> = match spec.get("panels").and_then(|p| p.as_array()) {
        Some(a) if !a.is_empty() => a.iter().collect(),
        _ => vec![spec],
    };
    let n = panels_v.len();
    let rows = spec["layout"]["rows"].as_u64().map(|r| r as usize).filter(|r| *r > 0);
    let cols = spec["layout"]["cols"].as_u64().map(|c| c as usize).filter(|c| *c > 0);
    let (rows, cols) = match (rows, cols) {
        (Some(r), Some(c)) if r * c >= n => (r, c),
        (Some(r), _) => (r, n.div_ceil(r)),
        (_, Some(c)) => (n.div_ceil(c), c),
        _ => (1, n),
    };
    let cell = (w as usize / cols).min(h as usize / rows) as f64;
    let font = (cell / 30.0).clamp(16.0, 36.0) as u32;

    let mut buf = vec![255u8; (w * h * 3) as usize];
    {
        let root = BitMapBackend::with_buffer(&mut buf, (w, h)).into_drawing_area();
        root.fill(&WHITE).map_err(err)?;
        let areas = root.split_evenly((rows, cols));
        for (pv, area) in panels_v.iter().zip(areas.iter()) {
            let p = Panel::new(pv, font);
            if p.series.is_empty() && p.kind != "heatmap" {
                bail!("panel has no series");
            }
            match p.kind.as_str() {
                "radar" => draw_radar(&p, area)?,
                "heatmap" => draw_heatmap(&p, area)?,
                "hbar" | "horizontal_bar" => draw_hbar(&p, area)?,
                _ => draw_xy(&p, area)?,
            }
        }
        root.present().map_err(err)?;
    }
    let img = image::RgbImage::from_raw(w, h, buf).ok_or_else(|| anyhow!("bad buffer"))?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

fn title_of<'b>(p: &'b Panel) -> Option<&'b str> {
    p.v["title"].as_str().filter(|t| !t.trim().is_empty())
}

/// bar / grouped_bar / stacked_bar / line / scatter / area
fn draw_xy(p: &Panel, area: &DrawingArea<BitMapBackend, Shift>) -> Result<()> {
    let f = p.font;
    let kind = p.kind.as_str();
    let is_bar = matches!(kind, "bar" | "grouped_bar" | "stacked_bar");
    let numeric_x = !is_bar && p.series.iter().any(|s| s.x.iter().any(|x| x.is_some()));
    let ncat = p.categories.len().max(p.series.iter().map(|s| s.values.len()).max().unwrap_or(0));
    let value_labels = p.v["value_labels"].as_bool().unwrap_or(false);
    let vfmt = p.v["value_format"].as_str();

    // ----- y extents
    let mut ys: Vec<f64> = Vec::new();
    if kind == "stacked_bar" {
        for i in 0..ncat {
            ys.push(p.series.iter().filter_map(|s| s.values.get(i).copied().flatten()).filter(|v| *v > 0.0).sum());
            ys.push(p.series.iter().filter_map(|s| s.values.get(i).copied().flatten()).filter(|v| *v < 0.0).sum());
        }
    } else {
        for s in &p.series {
            for (i, v) in s.values.iter().enumerate() {
                if let Some(v) = v {
                    let e = s.errors.get(i).copied().flatten().unwrap_or(0.0);
                    ys.extend([v + e, v - e]);
                }
            }
        }
    }
    let ys: Vec<f64> = ys.into_iter().filter_map(|v| tf(p.log_y, v)).collect();
    if ys.is_empty() {
        bail!("no numeric values");
    }
    let (ymin, ymax) = ys.iter().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let (y0, y1) = match p.range("y_range").and_then(|(a, b)| Some((tf(p.log_y, a)?, tf(p.log_y, b)?))) {
        Some(r) => r,
        None => padded(ymin, ymax, is_bar && !p.log_y, if value_labels { 0.14 } else { 0.08 }),
    };

    // ----- x extents
    let (x0, x1) = if numeric_x {
        let xs: Vec<f64> = p.series.iter().flat_map(|s| s.x.iter().filter_map(|x| x.and_then(|x| tf(p.log_x, x)))).collect();
        match p.range("x_range").and_then(|(a, b)| Some((tf(p.log_x, a)?, tf(p.log_x, b)?))) {
            Some(r) => r,
            None => {
                let (a, b) = xs.iter().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
                let pad = ((b - a).abs() * 0.04).max(1e-9);
                (a - pad, b + pad)
            }
        }
    } else {
        (-0.5, ncat as f64 - 0.5)
    };

    let mut cb = ChartBuilder::on(area);
    cb.margin(f).x_label_area_size(f * 3).y_label_area_size(f * 4);
    if let Some(t) = title_of(p) {
        cb.caption(t, (FONT, f + 4).into_font().style(FontStyle::Bold));
    }
    let mut chart = cb.build_cartesian_2d(x0..x1, y0..y1).map_err(err)?;

    let cats = p.categories.clone();
    let log_x = p.log_x;
    let log_y = p.log_y;
    let xfmt = move |v: &f64| -> String {
        if numeric_x {
            return fmt_num(if log_x { 10f64.powf(*v) } else { *v });
        }
        let r = v.round();
        if (v - r).abs() < 1e-6 && r >= 0.0 { cats.get(r as usize).cloned().unwrap_or_default() } else { String::new() }
    };
    let yfmt = move |v: &f64| fmt_num(if log_y { 10f64.powf(*v) } else { *v });
    let longest = p.categories.iter().map(|c| c.chars().count()).max().unwrap_or(0);
    let crowded = !numeric_x && longest * ncat > 70;
    let xfont = if crowded { (f as f64 * 0.8) as u32 } else { f };
    let mut mesh = chart.configure_mesh();
    mesh.x_desc(p.v["x_label"].as_str().unwrap_or(""))
        .y_desc(p.v["y_label"].as_str().unwrap_or(""))
        .x_label_formatter(&xfmt)
        .y_label_formatter(&yfmt)
        .x_label_style((FONT, xfont).into_font().color(&AXIS))
        .y_label_style((FONT, f).into_font().color(&AXIS))
        .axis_desc_style((FONT, f + 2).into_font().color(&AXIS))
        .axis_style(AXIS.stroke_width(2))
        .bold_line_style(GRID.stroke_width(1))
        .light_line_style(WHITE.mix(0.0))
        .y_labels(7);
    if !numeric_x {
        mesh.x_labels(ncat.max(1)).disable_x_mesh();
    } else {
        mesh.x_labels(8);
    }
    if !p.v["grid"].as_bool().unwrap_or(true) {
        mesh.disable_mesh();
    }
    mesh.draw().map_err(err)?;

    let nser = p.series.len().max(1);
    let mut stack_pos = vec![0.0f64; ncat];
    let mut stack_neg = vec![0.0f64; ncat];
    for (si, s) in p.series.iter().enumerate() {
        let color = s.color;
        let dark = darker(color, 0.7);
        let stroke = if s.highlight { 5 } else { 3 };
        let legend_color = color;
        let is_line = matches!(kind, "line" | "area");
        let name = s.name.clone();
        macro_rules! labelled {
            ($anno:expr) => {{
                let anno = $anno;
                if !name.is_empty() {
                    anno.label(name.clone()).legend(move |(x, y)| {
                        if is_line {
                            PathElement::new(vec![(x, y), (x + 24, y)], legend_color.stroke_width(4)).into_dyn()
                        } else {
                            Rectangle::new([(x, y - 8), (x + 18, y + 8)], legend_color.filled()).into_dyn()
                        }
                    });
                }
            }};
        }
        match kind {
            "bar" | "grouped_bar" | "stacked_bar" => {
                let group_w = 0.8;
                let bw = if kind == "stacked_bar" { group_w } else { group_w / nser as f64 };
                let mut rects = Vec::new();
                let mut labels = Vec::new();
                let mut errs = Vec::new();
                for (i, v) in s.values.iter().enumerate() {
                    let Some(v) = v else { continue };
                    let (left, base, top) = if kind == "stacked_bar" {
                        let left = i as f64 - group_w / 2.0;
                        if *v >= 0.0 {
                            let b = stack_pos[i];
                            stack_pos[i] += v;
                            (left, b, b + v)
                        } else {
                            let b = stack_neg[i];
                            stack_neg[i] += v;
                            (left, b, b + v)
                        }
                    } else {
                        (i as f64 - group_w / 2.0 + bw * si as f64, if log_y { y0 } else { 0.0f64.max(y0) }, *v)
                    };
                    let Some(top_t) = tf(log_y, top) else { continue };
                    let base_t = if kind == "stacked_bar" { tf(log_y, base).unwrap_or(y0) } else { base };
                    let (l, r) = (left + bw * 0.06, left + bw * 0.94);
                    rects.push(Rectangle::new([(l, base_t), (r, top_t)], color.filled()));
                    rects.push(Rectangle::new(
                        [(l, base_t), (r, top_t)],
                        darker(color, if s.highlight { 0.45 } else { 0.75 }).stroke_width(if s.highlight { 3 } else { 1 }),
                    ));
                    let cx = (l + r) / 2.0;
                    let mut label_y = top_t;
                    if let Some(e) = s.errors.get(i).copied().flatten()
                        && let (Some(a), Some(b)) = (tf(log_y, top - e), tf(log_y, top + e))
                    {
                        errs.push(ErrorBar::new_vertical(cx, a, top_t, b, AXIS.stroke_width(2), (f as f64 * 0.6) as u32));
                        label_y = label_y.max(b);
                    }
                    if value_labels {
                        labels.push(Text::new(
                            fmt_value(*v, vfmt),
                            (cx, if kind == "stacked_bar" { (base_t + top_t) / 2.0 } else { label_y }),
                            label_style(f, &AXIS),
                        ));
                    }
                }
                labelled!(chart.draw_series(rects).map_err(err)?);
                chart.draw_series(errs).map_err(err)?;
                chart.draw_series(labels).map_err(err)?;
            }
            _ => {
                let pts: Vec<(f64, f64)> = s
                    .values
                    .iter()
                    .enumerate()
                    .filter_map(|(i, v)| {
                        let x = if numeric_x { s.x.get(i).copied().flatten()? } else { i as f64 };
                        Some((tf(log_x, x)?, tf(log_y, (*v)?)?))
                    })
                    .collect();
                let style = color.stroke_width(stroke);
                if kind == "area" {
                    labelled!(chart.draw_series(AreaSeries::new(pts.clone(), y0, color.mix(0.22)).border_style(style)).map_err(err)?);
                } else if kind == "scatter" {
                    labelled!(
                        chart.draw_series(pts.iter().map(|&c| EmptyElement::at(c) + Polygon::new(marker_shape(&s.marker, f), color.filled()))).map_err(err)?
                    );
                } else if s.dashed {
                    labelled!(chart.draw_series(DashedLineSeries::new(pts.clone(), f / 2 + 4, f / 3 + 2, style)).map_err(err)?);
                } else {
                    labelled!(chart.draw_series(LineSeries::new(pts.clone(), style)).map_err(err)?);
                }
                if kind != "scatter" && s.marker != "none" {
                    chart.draw_series(pts.iter().map(|&c| EmptyElement::at(c) + Polygon::new(marker_shape(&s.marker, f), color.filled()))).map_err(err)?;
                }
                let mut errs = Vec::new();
                for (i, &(x, y)) in pts.iter().enumerate() {
                    if let (Some(e), Some(raw)) = (s.errors.get(i).copied().flatten(), s.values.get(i).copied().flatten())
                        && let (Some(a), Some(b)) = (tf(log_y, raw - e), tf(log_y, raw + e))
                    {
                        errs.push(ErrorBar::new_vertical(x, a, y, b, color.stroke_width(2), (f as f64 * 0.5) as u32));
                    }
                }
                chart.draw_series(errs).map_err(err)?;
                if value_labels {
                    chart
                        .draw_series(pts.iter().zip(s.values.iter().flatten()).map(|(&c, raw)| Text::new(fmt_value(*raw, vfmt), c, label_style(f, &dark))))
                        .map_err(err)?;
                }
            }
        }
    }
    if let Some(pos) = p.legend_pos()
        && p.series.iter().any(|s| !s.name.is_empty())
    {
        chart
            .configure_series_labels()
            .position(pos)
            .margin(f / 2)
            .label_font((FONT, (f as f64 * 0.85) as u32))
            .background_style(WHITE.mix(0.88))
            .border_style(GRID.stroke_width(1))
            .draw()
            .map_err(err)?;
    }
    Ok(())
}

fn label_style<'a>(f: u32, c: &'a RGBColor) -> TextStyle<'a> {
    TextStyle::from((FONT, (f as f64 * 0.8) as u32).into_font()).color(c).pos(Pos::new(HPos::Center, VPos::Bottom))
}

/// Marker outline (pixel offsets around the data point) for the given marker kind.
fn marker_shape(kind: &str, f: u32) -> Vec<(i32, i32)> {
    let r = (f as f64 * 0.32).max(5.0) as i32;
    match kind {
        "square" | "s" => vec![(-r, -r), (r, -r), (r, r), (-r, r)],
        "triangle" | "^" => vec![(0, -r - 2), (r + 1, r), (-r - 1, r)],
        "diamond" | "d" => vec![(0, -r - 2), (r + 2, 0), (0, r + 2), (-r - 2, 0)],
        _ => (0..20)
            .map(|k| {
                let a = k as f64 / 20.0 * std::f64::consts::TAU;
                ((a.cos() * r as f64).round() as i32, (a.sin() * r as f64).round() as i32)
            })
            .collect(),
    }
}

fn draw_hbar(p: &Panel, area: &DrawingArea<BitMapBackend, Shift>) -> Result<()> {
    let f = p.font;
    let n = p.categories.len().max(p.series.iter().map(|s| s.values.len()).max().unwrap_or(0));
    let vals: Vec<f64> = p.series.iter().flat_map(|s| s.values.iter().flatten().copied()).collect();
    if vals.is_empty() {
        bail!("no values");
    }
    let (lo, hi) = vals.iter().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let value_labels = p.v["value_labels"].as_bool().unwrap_or(false);
    let (x0, x1) = p.range("x_range").or(p.range("y_range")).unwrap_or_else(|| padded(lo, hi, true, if value_labels { 0.16 } else { 0.08 }));
    let longest = p.categories.iter().map(|c| c.chars().count()).max().unwrap_or(4) as u32;
    let mut cb = ChartBuilder::on(area);
    cb.margin(f).x_label_area_size(f * 3).y_label_area_size((longest * f * 6 / 10 + f).min(area.dim_in_pixel().0 / 2));
    if let Some(t) = title_of(p) {
        cb.caption(t, (FONT, f + 4).into_font().style(FontStyle::Bold));
    }
    let mut chart = cb.build_cartesian_2d(x0..x1, -0.5..n as f64 - 0.5).map_err(err)?;
    let cats = p.categories.clone();
    let yfmt = move |v: &f64| {
        let r = v.round();
        if (v - r).abs() < 1e-6 && r >= 0.0 && (r as usize) < n { cats.get(n - 1 - r as usize).cloned().unwrap_or_default() } else { String::new() }
    };
    chart
        .configure_mesh()
        .x_desc(p.v["x_label"].as_str().or(p.v["y_label"].as_str()).unwrap_or(""))
        .y_label_formatter(&yfmt)
        .x_label_formatter(&|v| fmt_num(*v))
        .y_labels(n.max(1))
        .disable_y_mesh()
        .label_style((FONT, f).into_font().color(&AXIS))
        .axis_desc_style((FONT, f + 2).into_font().color(&AXIS))
        .axis_style(AXIS.stroke_width(2))
        .bold_line_style(GRID.stroke_width(1))
        .light_line_style(WHITE.mix(0.0))
        .draw()
        .map_err(err)?;
    let m = p.series.len().max(1);
    let bh = 0.8 / m as f64;
    for (si, s) in p.series.iter().enumerate() {
        let color = s.color;
        let mut rects = Vec::new();
        let mut labels = Vec::new();
        for (i, v) in s.values.iter().enumerate() {
            let Some(v) = v else { continue };
            let yc = (n - 1 - i) as f64;
            let top = yc + 0.4 - bh * si as f64;
            let (t, b) = (top - bh * 0.06, top - bh * 0.94);
            rects.push(Rectangle::new([(0.0f64.max(x0), b), (*v, t)], color.filled()));
            if value_labels {
                labels.push(Text::new(
                    format!(" {}", fmt_value(*v, p.v["value_format"].as_str())),
                    (*v, (t + b) / 2.0),
                    TextStyle::from((FONT, (f as f64 * 0.8) as u32).into_font()).color(&AXIS).pos(Pos::new(HPos::Left, VPos::Center)),
                ));
            }
        }
        let a = chart.draw_series(rects).map_err(err)?;
        if !s.name.is_empty() && m > 1 {
            a.label(s.name.clone()).legend(move |(x, y)| Rectangle::new([(x, y - 8), (x + 18, y + 8)], color.filled()));
        }
        chart.draw_series(labels).map_err(err)?;
    }
    if m > 1
        && let Some(pos) = p.legend_pos()
    {
        chart
            .configure_series_labels()
            .position(pos)
            .label_font((FONT, (f as f64 * 0.85) as u32))
            .background_style(WHITE.mix(0.88))
            .border_style(GRID)
            .draw()
            .map_err(err)?;
    }
    Ok(())
}

fn draw_radar(p: &Panel, area: &DrawingArea<BitMapBackend, Shift>) -> Result<()> {
    let f = p.font;
    let k = p.categories.len().max(p.series.iter().map(|s| s.values.len()).max().unwrap_or(0));
    if k < 3 {
        bail!("radar needs >= 3 axes");
    }
    let vmax = p.range("y_range").map(|r| r.1).unwrap_or_else(|| {
        let m = p.series.iter().flat_map(|s| s.values.iter().flatten().copied()).fold(f64::MIN, f64::max);
        if m <= 1.0 { 1.0 } else { m * 1.05 }
    });
    let vmin = p.range("y_range").map(|r| r.0).unwrap_or(0.0);
    let mut cb = ChartBuilder::on(area);
    cb.margin(f * 2);
    if let Some(t) = title_of(p) {
        cb.caption(t, (FONT, f + 4).into_font().style(FontStyle::Bold));
    }
    let (pw, ph) = area.dim_in_pixel();
    let aspect = pw as f64 / ph.max(1) as f64;
    let yr = 1.32;
    let xr = yr * aspect.max(1.0);
    let mut chart = cb.build_cartesian_2d(-xr..xr, -yr..yr).map_err(err)?;
    let ang = |i: usize| std::f64::consts::FRAC_PI_2 - 2.0 * std::f64::consts::PI * i as f64 / k as f64;
    let pt = |i: usize, r: f64| (r * ang(i).cos(), r * ang(i).sin());
    for lvl in 1..=4 {
        let r = lvl as f64 / 4.0;
        let mut ring: Vec<(f64, f64)> = (0..k).map(|i| pt(i, r)).collect();
        ring.push(ring[0]);
        chart.draw_series(std::iter::once(PathElement::new(ring, GRID.stroke_width(2)))).map_err(err)?;
        let label = fmt_num(vmin + (vmax - vmin) * r);
        chart
            .draw_series(std::iter::once(Text::new(
                label,
                pt(0, r),
                TextStyle::from((FONT, (f as f64 * 0.7) as u32).into_font()).color(&RGBColor(0x88, 0x88, 0x88)).pos(Pos::new(HPos::Left, VPos::Bottom)),
            )))
            .map_err(err)?;
    }
    for i in 0..k {
        chart.draw_series(std::iter::once(PathElement::new(vec![(0.0, 0.0), pt(i, 1.0)], GRID.stroke_width(2)))).map_err(err)?;
        let (x, y) = pt(i, 1.13);
        let h = if x.abs() < 0.1 {
            HPos::Center
        } else if x > 0.0 {
            HPos::Left
        } else {
            HPos::Right
        };
        let v = if y.abs() < 0.1 {
            VPos::Center
        } else if y > 0.0 {
            VPos::Bottom
        } else {
            VPos::Top
        };
        let name = p.categories.get(i).cloned().unwrap_or_default();
        chart.draw_series(std::iter::once(Text::new(name, (x, y), TextStyle::from((FONT, f).into_font()).color(&AXIS).pos(Pos::new(h, v))))).map_err(err)?;
    }
    for s in &p.series {
        let color = s.color;
        let mut pts: Vec<(f64, f64)> = (0..k)
            .map(|i| {
                let v = s.values.get(i).copied().flatten().unwrap_or(vmin);
                pt(i, ((v - vmin) / (vmax - vmin)).clamp(0.0, 1.05))
            })
            .collect();
        chart.draw_series(std::iter::once(Polygon::new(pts.clone(), color.mix(if s.highlight { 0.28 } else { 0.14 })))).map_err(err)?;
        pts.push(pts[0]);
        let a = chart.draw_series(std::iter::once(PathElement::new(pts.clone(), color.stroke_width(if s.highlight { 5 } else { 3 })))).map_err(err)?;
        if !s.name.is_empty() {
            a.label(s.name.clone()).legend(move |(x, y)| PathElement::new(vec![(x, y), (x + 24, y)], color.stroke_width(4)));
        }
        chart.draw_series(pts[..k].iter().map(|&c| EmptyElement::at(c) + Polygon::new(marker_shape(&s.marker, f), color.filled()))).map_err(err)?;
    }
    if let Some(pos) = p.legend_pos() {
        chart
            .configure_series_labels()
            .position(pos)
            .label_font((FONT, (f as f64 * 0.85) as u32))
            .background_style(WHITE.mix(0.88))
            .border_style(GRID)
            .draw()
            .map_err(err)?;
    }
    Ok(())
}

fn colormap(name: &str, t: f64) -> RGBColor {
    let stops: &[(u8, u8, u8)] = match name {
        "viridis" => &[(68, 1, 84), (59, 82, 139), (33, 145, 140), (94, 201, 98), (253, 231, 37)],
        "reds" => &[(255, 245, 240), (252, 146, 114), (203, 24, 29), (103, 0, 13)],
        "greens" => &[(247, 252, 245), (161, 217, 155), (49, 163, 84), (0, 68, 27)],
        "coolwarm" => &[(59, 76, 192), (141, 176, 254), (221, 221, 221), (244, 154, 123), (180, 4, 38)],
        _ => &[(247, 251, 255), (158, 202, 225), (66, 146, 198), (8, 48, 107)],
    };
    let t = t.clamp(0.0, 1.0) * (stops.len() - 1) as f64;
    let i = (t.floor() as usize).min(stops.len() - 2);
    let u = t - i as f64;
    let (a, b) = (stops[i], stops[i + 1]);
    let l = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * u) as u8;
    RGBColor(l(a.0, b.0), l(a.1, b.1), l(a.2, b.2))
}

fn draw_heatmap(p: &Panel, area: &DrawingArea<BitMapBackend, Shift>) -> Result<()> {
    let f = p.font;
    let matrix: Vec<Vec<Option<f64>>> = p.v["matrix"].as_array().map(|r| r.iter().map(|row| nums(Some(row))).collect()).unwrap_or_default();
    if matrix.is_empty() {
        bail!("heatmap needs matrix");
    }
    let rows = strs(p.v.get("rows"));
    let nr = matrix.len();
    let nc = matrix.iter().map(|r| r.len()).max().unwrap_or(0).max(p.categories.len());
    let all: Vec<f64> = matrix.iter().flatten().flatten().copied().collect();
    let (lo, hi) = p.range("value_range").unwrap_or_else(|| all.iter().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v))));
    let cmap = p.v["colormap"].as_str().unwrap_or("blues").to_lowercase();
    let longest = rows.iter().map(|c| c.chars().count()).max().unwrap_or(4) as u32;
    let mut cb = ChartBuilder::on(area);
    cb.margin(f).x_label_area_size(f * 3).y_label_area_size((longest * f * 6 / 10 + f).min(area.dim_in_pixel().0 / 2));
    if let Some(t) = title_of(p) {
        cb.caption(t, (FONT, f + 4).into_font().style(FontStyle::Bold));
    }
    let mut chart = cb.build_cartesian_2d(-0.5..nc as f64 - 0.5, -0.5..nr as f64 - 0.5).map_err(err)?;
    let cats = p.categories.clone();
    let rws = rows.clone();
    let xf = move |v: &f64| {
        let r = v.round();
        if (v - r).abs() < 1e-6 && r >= 0.0 { cats.get(r as usize).cloned().unwrap_or_default() } else { String::new() }
    };
    let yf = move |v: &f64| {
        let r = v.round();
        if (v - r).abs() < 1e-6 && r >= 0.0 && (r as usize) < nr { rws.get(nr - 1 - r as usize).cloned().unwrap_or_default() } else { String::new() }
    };
    chart
        .configure_mesh()
        .disable_mesh()
        .x_labels(nc.max(1))
        .y_labels(nr.max(1))
        .x_label_formatter(&xf)
        .y_label_formatter(&yf)
        .x_desc(p.v["x_label"].as_str().unwrap_or(""))
        .y_desc(p.v["y_label"].as_str().unwrap_or(""))
        .label_style((FONT, f).into_font().color(&AXIS))
        .axis_desc_style((FONT, f + 2).into_font().color(&AXIS))
        .axis_style(WHITE.mix(0.0))
        .draw()
        .map_err(err)?;
    let annotate = p.v["annotate"].as_bool().unwrap_or(true);
    let vfmt = p.v["value_format"].as_str();
    for (ri, row) in matrix.iter().enumerate() {
        let y = (nr - 1 - ri) as f64;
        for (ci, v) in row.iter().enumerate() {
            let Some(v) = v else { continue };
            let t = if hi > lo { (v - lo) / (hi - lo) } else { 0.5 };
            let c = colormap(&cmap, t);
            chart.draw_series(std::iter::once(Rectangle::new([(ci as f64 - 0.5, y - 0.5), (ci as f64 + 0.5, y + 0.5)], c.filled()))).map_err(err)?;
            chart.draw_series(std::iter::once(Rectangle::new([(ci as f64 - 0.5, y - 0.5), (ci as f64 + 0.5, y + 0.5)], WHITE.stroke_width(2)))).map_err(err)?;
            if annotate {
                let lum = 0.299 * c.0 as f64 + 0.587 * c.1 as f64 + 0.114 * c.2 as f64;
                let tc = if lum < 140.0 { WHITE } else { AXIS };
                chart
                    .draw_series(std::iter::once(Text::new(
                        fmt_value(*v, vfmt),
                        (ci as f64, y),
                        TextStyle::from((FONT, (f as f64 * 0.85) as u32).into_font()).color(&tc).pos(Pos::new(HPos::Center, VPos::Center)),
                    )))
                    .map_err(err)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn save(name: &str, spec: Value, aspect: &str) {
        let png = render_chart(&spec, aspect).expect(name);
        assert!(png.len() > 1000);
        let dir = std::env::temp_dir().join("po_charts");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}.png")), png).unwrap();
    }

    #[test]
    fn renders_all_kinds() {
        save(
            "grouped",
            json!({"panels": [{"type": "grouped_bar", "x_label": "Split", "y_label": "J&F (%)", "categories": ["Seen", "Unseen", "Mix"],
            "value_labels": true, "series": [
                {"name": "EEMC", "values": [42.8, 49.5, 46.2], "errors": [0.5, 0.7, 0.4]},
                {"name": "TSAM (Ours)", "values": [51.2, 56.9, 54.0], "highlight": true}]}]}),
            "16:9",
        );
        save(
            "line",
            json!({"type": "line", "x_label": "Epoch", "y_label": "Loss", "log_y": true, "legend": "upper right",
            "series": [{"name": "train", "x": [1,2,3,4,5], "values": [2.0, 1.1, 0.6, 0.35, 0.2]},
                       {"name": "val", "x": [1,2,3,4,5], "values": [2.2, 1.4, 0.9, 0.7, 0.66], "dashed": true, "marker": "square"}]}),
            "4:3",
        );
        save(
            "multi",
            json!({"layout": {"rows": 1, "cols": 3}, "panels": [
                {"type": "radar", "title": "Radar", "categories": ["Acc", "Speed", "Mem", "Robust", "Calib"], "series": [
                    {"name": "Ours", "values": [0.9, 0.7, 0.8, 0.85, 0.75], "highlight": true}, {"name": "Base", "values": [0.7, 0.8, 0.6, 0.6, 0.7]}]},
                {"type": "hbar", "title": "Ablation", "categories": ["full model", "w/o temporal", "w/o audio prompt"], "value_labels": true,
                 "series": [{"name": "J&F", "values": [54.0, 49.1, 47.3]}]},
                {"type": "heatmap", "title": "Sensitivity", "categories": ["1", "2", "4"], "rows": ["0.1", "0.5"], "matrix": [[50.1, 51.3, 52.0], [49.0, 53.4, 51.9]]}
            ]}),
            "21:9",
        );
        save(
            "stacked_scatter",
            json!({"layout": {"rows": 1, "cols": 2}, "panels": [
                {"type": "stacked_bar", "categories": ["A", "B"], "series": [{"name": "enc", "values": [3, 4]}, {"name": "dec", "values": [2, 1]}]},
                {"type": "scatter", "x_label": "GFLOPs", "y_label": "mIoU", "series": [{"name": "models", "x": [10, 40, 90], "values": [40, 48, 51], "marker": "diamond"}]}
            ]}),
            "16:9",
        );
    }

    #[test]
    fn rejects_empty() {
        assert!(render_chart(&json!({"type": "bar", "series": []}), "1:1").is_err());
    }
}
