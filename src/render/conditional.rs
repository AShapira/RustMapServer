//! Adapted from the existing S52GraphicFactory and the pinned OpenCPN procedures.
//! See NOTICE.md for attribution and the portrayal comparison for their limits.
use super::topology::Subset;
use super::{codes, number, position_key, Feature, Geometry, Painter, Pixel, Shape};
use crate::render::geometry::path_from_parts;

use crate::presentation::{Boundaries, ContourLabels, DisplaySettings, WaterColoring};

fn depth_color(
    low: Option<f64>,
    high: Option<f64>,
    s: &DisplaySettings,
    selected_contour: Option<f64>,
) -> &'static str {
    // Only the fill and its shallow pattern can use a common threshold.
    // Contour lines and danger rules still use the charted contour in each cell.
    let safety = match s.water_coloring {
        WaterColoring::Consistent => s.safety_contour,
        WaterColoring::PerCell => selected_contour.unwrap_or(s.safety_contour),
    };
    match low {
        None => "NODTA",
        Some(d) if d < 0. && high.is_none_or(|h| h <= 0.) => "DEPIT",
        Some(d) if d < safety && (s.depth_shades == 2 || d < s.shallow_contour) => "DEPVS",
        Some(d) if d < safety => "DEPMS",
        Some(d) if s.depth_shades == 4 && d < s.deep_contour => "DEPMD",
        _ => "DEPDW",
    }
}

impl Painter<'_> {
    pub(super) fn conditional(&mut self, procedure: &str, f: &Feature, shape: &Shape) {
        let p = shape.anchor;
        match procedure {
            "DEPARE01" | "DEPARE02" => {
                if !shape.polygon {
                    return self.line(shape, "DEPCN", 1., "SOLD");
                }
                let dredged = f.class == "DRGARE";
                let color = depth_color(
                    number(f, "DRVAL1"),
                    number(f, "DRVAL2"),
                    self.settings,
                    self.contour,
                );
                self.fill(shape, color);
                if self.settings.shallow_pattern && matches!(color, "DEPVS" | "DEPMS") {
                    self.pattern(shape, "DIAMOND1")
                }
                if dredged {
                    self.pattern(shape, "DRGARE01");
                    self.line(shape, "CHGRF", 1., "DASH");
                }
            }
            "DEPCNT02" => {
                let safe = super::safety_contour(f, self.contour);
                let (token, width) = if safe { ("DEPSC", 2.) } else { ("DEPCN", 1.) };
                if self.settings.contour_labels == ContourLabels::All
                    || (safe && self.settings.contour_labels == ContourLabels::Safety)
                {
                    if let Some(d) = super::visibility::contour_value(f) {
                        let value = self.settings.depth_units.convert(d);
                        let text = format!("{value:.1}").trim_end_matches(".0").to_owned();
                        for part in shape.strokes(Subset::All).0 {
                            let mut next = 36.;
                            for edge in part.windows(2) {
                                let [a, b] = [edge[0], edge[1]];
                                let dx = b[0] - a[0];
                                let dy = b[1] - a[1];
                                let length = dx.hypot(dy);
                                if length == 0. {
                                    continue;
                                }
                                while next < length {
                                    self.label(
                                        text.clone(),
                                        [a[0] + dx * next / length, a[1] + dy * next / length - 2.],
                                        token,
                                    );
                                    next += 240.;
                                }
                                next -= length;
                            }
                        }
                    }
                }
                if shape.native.is_some() && self.settings.low_accuracy {
                    self.strokes = Subset::Normal;
                    self.line(shape, token, width, "SOLD");
                    self.strokes = Subset::Low;
                    self.line(shape, token, width, "DASH");
                    self.strokes = Subset::All;
                } else {
                    self.line(
                        shape,
                        token,
                        width,
                        if (2..10).contains(&self.quapos) {
                            "DASH"
                        } else {
                            "SOLD"
                        },
                    );
                }
            }
            "SOUNDG02" => {
                let depth = number(f, "DEPTH").or(match f.geometry {
                    Geometry::Point(pt) => Some(pt[2]),
                    _ => None,
                });
                if let Some(z) = depth {
                    self.sounding(f, z, p);
                }
            }
            name if name.starts_with("LIGHTS") => self.light(f, p),
            name if name.starts_with("WRECKS") && shape.path.is_none() => {
                let depth = number(f, "VALSOU");
                let glyph = match depth {
                    Some(d) if d <= self.contour.unwrap_or(self.settings.safety_contour) => {
                        "DANGER51"
                    }
                    Some(_) => "DANGER52",
                    None if codes(f, "CATWRK", &[1]) && codes(f, "WATLEV", &[3]) => "WRECKS04",
                    None if codes(f, "CATWRK", &[4, 5]) || codes(f, "WATLEV", &[1, 2, 4, 5]) => {
                        "WRECKS01"
                    }
                    None => "WRECKS05",
                };
                self.symbol(glyph, p, 0.);
                if let Some(z) = depth {
                    if codes(f, "QUASOU", &[7]) {
                        self.symbol("WRECKS07", p, 0.);
                    }
                    self.sounding(f, z, p);
                    if self.settings.label(0) {
                        self.label("Wk".into(), [p[0] + 18., p[1]], "CHBLK");
                    }
                }
            }
            name if name.starts_with("WRECKS") || name.starts_with("OBSTRN") => {
                if shape.path.is_none() {
                    self.symbol("DANGER01", p, 0.);
                } else {
                    self.line(shape, "CHBLK", 2., "DOTT");
                }
            }
            name if name.starts_with("RESARE") || name.starts_with("RESTRN") => {
                let area = name.starts_with("RESARE");
                if area {
                    if self.settings.boundaries == Boundaries::Symbolized {
                        self.complex_line(shape, "RESARE51")
                    } else {
                        self.line(shape, "CHMGD", 2., "DASH")
                    }
                }
                if let Some(glyph) = restriction(f, area) {
                    self.symbol(glyph, p, 0.);
                }
            }
            name if name.starts_with("TOPMAR") => {
                let floating = matches!(f.geometry,Geometry::Point(x) if self.buoy_positions.contains(&position_key(x)));
                const FIXED: [u8; 34] = [
                    0, 22, 24, 30, 32, 33, 34, 85, 86, 36, 28, 27, 14, 25, 26, 88, 87, 0, 30, 33,
                    34, 33, 34, 34, 22, 24, 30, 86, 89, 22, 86, 14, 30, 0,
                ];
                const BUOY: [u8; 34] = [
                    0, 2, 4, 10, 12, 13, 14, 65, 17, 16, 8, 7, 14, 5, 6, 0, 0, 0, 10, 13, 14, 13,
                    14, 14, 2, 4, 10, 17, 18, 2, 17, 14, 10, 0,
                ];
                let shape = number(f, "TOPSHP").unwrap_or(0.) as usize;
                let glyph = match (if floating { BUOY } else { FIXED }).get(shape) {
                    _ if shape == 0 => "QUESMRK1".into(),
                    Some(v) if *v > 0 => format!("TOPMAR{v:02}"),
                    _ => format!("TMARDEF{}", if floating { 2 } else { 1 }),
                };
                self.symbol(&glyph, p, 0.);
            }
            name if name.starts_with("SLCONS")
                || name.starts_with("QUAP")
                || name.starts_with("QUALIN") =>
            {
                let construction = name.starts_with("SLCONS");
                let q = self.quapos;
                if shape.path.is_none() {
                    if (2..10).contains(&q) {
                        self.symbol(
                            match (q, construction) {
                                (4, false) => "QUAPOS01",
                                (5, false) => "QUAPOS02",
                                (7 | 8, false) => "QUAPOS03",
                                _ => "LOWACC01",
                            },
                            p,
                            0.,
                        );
                    }
                    return;
                }
                if construction && shape.polygon {
                    self.pattern(shape, "CROSSX01");
                }
                if shape.native.is_none() && (2..10).contains(&q) {
                    self.complex_line(shape, "LOWACC21");
                    return;
                }
                self.strokes = if self.settings.low_accuracy {
                    Subset::Normal
                } else {
                    Subset::All
                };
                let (width, style) = if !construction {
                    if f.class == "COALNE" && codes(f, "CONRAD", &[1]) {
                        self.line(shape, "CHMGF", 3., "SOLD");
                    }
                    (1., "SOLD")
                } else if codes(f, "CONDTN", &[1, 2]) {
                    (1., "DASH")
                } else if codes(f, "CATSLC", &[6, 15, 16]) {
                    (4., "SOLD")
                } else if codes(f, "WATLEV", &[3, 4]) {
                    (2., "DASH")
                } else {
                    (2., "SOLD")
                };
                self.line(shape, "CSTLN", width, style);
                if self.settings.low_accuracy {
                    self.strokes = Subset::Low;
                    self.complex_line(shape, "LOWACC21");
                }
                self.strokes = Subset::All;
            }
            "DATCVR01" => self.complex_line(shape, "SCLBDY51"),
            _ => {
                if shape.path.is_none() {
                    self.symbol("QUESMRK1", p, 0.)
                } else {
                    self.line(shape, "CHMGD", 1., "DASH")
                }
            }
        }
    }

    fn sounding(&mut self, f: &Feature, original: f64, p: Pixel) {
        if !original.is_finite() {
            return;
        }
        let depth = self
            .settings
            .depth_units
            .convert(original)
            .clamp(-9999., 99999.);
        let prefix = if original <= self.settings.safety_depth {
            "SOUNDS"
        } else {
            "SOUNDG"
        };
        let inaccurate = (2..10).contains(&self.quapos);
        let mut glyph = |suffix: &str| self.symbol(&format!("{prefix}{suffix}"), p, 0.);
        if codes(f, "TECSOU", &[6]) {
            glyph("B1");
        }
        if codes(f, "QUASOU", &[3, 4, 5, 8, 9]) || codes(f, "STATUS", &[18]) || inaccurate {
            glyph("C2");
        }
        let whole = depth.abs() as u32;
        let fraction = ((depth.abs() * 10. + 1e-7) as u32) % 10;
        if depth.abs() < 31. {
            if whole >= 10 {
                glyph(&format!("2{}", whole / 10));
            }
            glyph(&format!("1{}", whole % 10));
            if fraction > 0 {
                glyph(&format!("5{fraction}"));
            }
        } else {
            let digits = whole.to_string();
            let position = match digits.len() {
                1 => "1",
                2 if depth < 0. => "21",
                2 => "10",
                3 => "210",
                4 => "2104",
                _ => "32104",
            };
            for (pos, digit) in position.chars().zip(digits.chars()) {
                glyph(&format!("{pos}{digit}"));
            }
        }
        if depth < 0. {
            glyph("A1");
        }
    }

    // Full sector legs can cross the view even when the light is well outside
    // the symbol gutter. Clip before dashing at large zoom levels.
    pub(super) fn full_sector_lines(&mut self, f: &Feature, p: [f64; 2]) {
        let Some((a, b)) = number(f, "SECTR1").zip(number(f, "SECTR2")) else {
            return;
        };
        if (b - a).rem_euclid(360.) < 1. || codes(f, "CATLIT", &[8, 9, 11]) {
            return;
        }
        let length = number(f, "VALNMR")
            .filter(|r| *r > 0.)
            .map_or(25. / 0.28, |r| r * 1852. / self.metres_per_pixel);
        let bounds = [
            -2.,
            -2.,
            self.canvas.width() as f64 + 2.,
            self.canvas.height() as f64 + 2.,
        ];
        for bearing in [a, b] {
            let angle = (bearing + 180.).to_radians();
            let end = [p[0] + length * angle.sin(), p[1] - length * angle.cos()];
            if let Some([start, end]) = super::geometry::clip_segment(p, end, bounds) {
                if let Some(path) = path_from_parts(&[vec![start, end]], false) {
                    self.stroke(&path, "CHBLK", 0.7, "DASH");
                }
            }
        }
    }

    fn light(&mut self, f: &Feature, p: Pixel) {
        if codes(f, "CATLIT", &[8, 11]) {
            self.symbol("LIGHTS82", p, 0.);
        } else if codes(f, "CATLIT", &[9]) {
            self.symbol("LIGHTS81", p, 0.);
        } else {
            let color = if codes(f, "COLOUR", &[3]) {
                "LITRD"
            } else if codes(f, "COLOUR", &[4]) {
                "LITGN"
            } else if codes(f, "COLOUR", &[1, 6, 9, 11]) {
                "LITYW"
            } else {
                "CHMGD"
            };
            let sector = number(f, "SECTR1").zip(number(f, "SECTR2"));
            let range = number(f, "VALNMR").unwrap_or(9.);
            if sector.is_none() && range < 10. {
                let glyph = match color {
                    "LITRD" => "LIGHTS11",
                    "LITGN" => "LIGHTS12",
                    "LITYW" => "LIGHTS13",
                    _ => "LITDEF11",
                };
                if codes(f, "CATLIT", &[1, 16]) {
                    if let Some(angle) = number(f, "ORIENT") {
                        self.symbol(glyph, p, (angle + 45.) as f32);
                    } else {
                        self.symbol("QUESMRK1", p, 0.);
                    }
                } else {
                    self.symbol(glyph, p, 0.);
                }
            } else {
                let radius_mm: f32 = if range < 7. {
                    3.
                } else if range < 15. {
                    10.
                } else if range < 30. {
                    15.
                } else {
                    20.
                };
                let radius = if sector.is_some() {
                    radius_mm.max(10.)
                } else {
                    radius_mm
                } / 0.28;
                let (start, sweep) = sector
                    .map(|(a, b)| ((a + 180.) as f32, (b - a).rem_euclid(360.) as f32))
                    .filter(|(_, sweep)| *sweep >= 1.)
                    .unwrap_or((0., 360.));
                let ray = |deg: f32, length: f32| {
                    let r = deg.to_radians();
                    [p[0] + length * r.sin(), p[1] - length * r.cos()]
                };
                let steps = (sweep / 4.).ceil() as usize;
                let arc = (0..=steps)
                    .map(|i| ray(start + sweep * i as f32 / steps as f32, radius))
                    .collect();
                if let Some(path) = path_from_parts(&[arc], false) {
                    let obscured = codes(f, "LITVIS", &[3, 7, 8]);
                    self.stroke(&path, if obscured { "CHBLK" } else { "OUTLW" }, 4., "SOLD");
                    self.stroke(
                        &path,
                        if obscured { "CHBRN" } else { color },
                        if obscured { 1. } else { 2. },
                        "SOLD",
                    );
                }
                if sweep < 360. {
                    if self.settings.full_sectors {
                        self.full_sector_lines(f, p.map(f64::from));
                    } else {
                        let legs = [
                            vec![p, ray(start, 25. / 0.28)],
                            vec![p, ray(start + sweep, 25. / 0.28)],
                        ];
                        if let Some(path) = path_from_parts(&legs, false) {
                            self.stroke(&path, "CHBLK", 0.7, "DASH");
                        }
                    }
                }
            }
        }
        if self.settings.label(23) {
            self.label(light_description(f), [p[0] + 19., p[1] - 10.], "CHBLK");
        }
    }
}

fn restriction(f: &Feature, area: bool) -> Option<&'static str> {
    let r = |choices: &[u8]| codes(f, "RESTRN", choices);
    let danger = area && codes(f, "CATREA", &[1, 8, 9, 12, 14, 19, 21, 25]);
    let info = area && codes(f, "CATREA", &[4, 5, 6, 7, 10, 18, 20, 22, 23, 24]);
    let other = r(&[9, 10, 11, 12, 13]);
    if f.attributes.get("RESTRN").is_none_or(|s| s.is_empty()) {
        return if !area {
            None
        } else if danger {
            Some(if info { "CTYARE71" } else { "CTYARE51" })
        } else {
            Some(if info { "INFARE51" } else { "RSRDEF51" })
        };
    }
    Some(if r(&[7, 8, 14]) {
        if danger || r(&[1, 2, 3, 4, 5, 6]) {
            "ENTRES61"
        } else if other || info {
            "ENTRES71"
        } else {
            "ENTRES51"
        }
    } else if r(&[1, 2]) {
        if danger || r(&[3, 4, 5, 6]) {
            "ACHRES61"
        } else if other || info {
            "ACHRES71"
        } else if area {
            "RESTRN51"
        } else {
            "ACHRES51"
        }
    } else if r(&[3, 4, 5, 6]) {
        if !danger && (other || info) {
            "FSHRES71"
        } else {
            "FSHRES51"
        }
    } else if other {
        "INFARE51"
    } else {
        "RSRDEF51"
    })
}

fn light_description(f: &Feature) -> String {
    const NAMES: [&str; 30] = [
        "", "F", "Fl", "LFl", "Q", "VQ", "UQ", "Iso", "Occ", "IQ", "IVQ", "IUQ", "Mo", "F + Fl",
        "Fl + LFl", "Occ + Fl", "F + LFl", "Al Occ", "Al LFl", "Al Fl", "Al Grp", "F", "F", "F",
        "F", "Q + LFl", "VQ + LFl", "UQ + LFl", "Alt", "F + Alt",
    ];
    let code = number(f, "LITCHR").unwrap_or(0.) as usize;
    let mut label = NAMES.get(code).unwrap_or(&"").to_string();
    if let Some(group) = f.attributes.get("SIGGRP").filter(|g| *g != "(1)") {
        label.push_str(group);
    }
    if number(f, "SECTR1").is_none() {
        if let Some(value) = f.attributes.get("COLOUR") {
            let colors: String = value
                .split(',')
                .filter_map(|s| match s.trim() {
                    "1" => Some('W'),
                    "3" => Some('R'),
                    "4" => Some('G'),
                    "6" | "9" | "11" => Some('Y'),
                    _ => None,
                })
                .collect();
            if !colors.is_empty() {
                label.push(' ');
                label.push_str(&colors);
            }
        }
    }
    for (field, unit) in [("SIGPER", "s"), ("HEIGHT", "m"), ("VALNMR", "Nm")] {
        if let Some(v) = number(f, field) {
            label.push_str(&format!(" {v}{unit}"));
        }
    }
    match code {
        21 | 23 => label.push_str(" (vert)"),
        22 | 24 => label.push_str(" (horz)"),
        _ => {}
    }
    label.trim().to_string()
}

#[test]
fn equal_depth_areas_match_across_cells_unless_per_cell_coloring_is_selected() {
    // South of Guam the same range straddles cells with different contour lines.
    let mut s = DisplaySettings::default();
    let water = |settings: &DisplaySettings, contour| {
        depth_color(Some(182.8), Some(1828.8), settings, contour)
    };
    assert_eq!(water(&s, Some(182.8)), "DEPDW");
    assert_eq!(water(&s, Some(1828.8)), "DEPDW");
    s.water_coloring = WaterColoring::PerCell;
    assert_eq!(water(&s, Some(182.8)), "DEPDW");
    assert_eq!(water(&s, Some(1828.8)), "DEPVS");
    assert_eq!(water(&s, None), "DEPDW");
}

#[test]
fn depth_bands_use_the_configured_threshold_and_keep_drying_areas() {
    let s = DisplaySettings {
        depth_shades: 4,
        safety_contour: 8.,
        ..Default::default()
    };
    let color = |z| depth_color(Some(z), None, &s, Some(10.));
    assert_eq!(color(-1.), "DEPIT");
    assert_eq!(color(1.9), "DEPVS");
    assert_eq!(color(2.), "DEPMS");
    assert_eq!(color(7.9), "DEPMS");
    assert_eq!(color(8.), "DEPMD");
    assert_eq!(color(10.), "DEPMD");
    assert_eq!(color(30.), "DEPDW");
    let s = DisplaySettings {
        water_coloring: WaterColoring::PerCell,
        ..s
    };
    assert_eq!(depth_color(Some(9.), None, &s, Some(10.)), "DEPMS");
    assert_eq!(depth_color(Some(10.), None, &s, Some(10.)), "DEPMD");
    assert_eq!(depth_color(Some(9.), None, &s, None), "DEPMD");
    assert_eq!(depth_color(None, None, &s, Some(10.)), "NODTA");
}
