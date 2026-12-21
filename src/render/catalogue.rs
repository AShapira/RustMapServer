//! The same pinned OpenCPN lookup tables, symbol pivots and compiled HPGL tiles
//! used by the GeoServer plugin. See the repository's NOTICE.md and COPYING.
use super::Palette;
use crate::chart::{Feature, Geometry};
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::OnceLock;
use tiny_skia::{Color, IntRect, Pixmap};

const XML: &str = include_str!("../../portrayal/upstream/chartsymbols.xml");
const STYLE_LIBRARY: &[u8] = include_bytes!("../../portrayal/style-library.zip");

#[derive(Debug)]
pub(super) struct Command {
    pub op: String,
    pub args: Vec<String>,
    pub literal: bool,
}

pub(super) struct Rule {
    pub priority: usize,
    pub base: bool,
    pub commands: Vec<Command>,
    codes: Vec<String>,
}

pub(super) struct Sprite {
    pub image: Pixmap,
    pub pivot: (i32, i32),
}

#[derive(Default)]
pub(super) struct Symbols {
    colors: HashMap<String, Color>,
    pub glyphs: HashMap<String, Sprite>,
    pub tiles: HashMap<String, Pixmap>,
}

impl Symbols {
    pub fn color(&self, token: &str) -> Color {
        self.colors
            .get(token)
            .copied()
            .unwrap_or(self.colors["CHMGD"])
    }
}

pub(super) struct Catalogue {
    rules: HashMap<String, [Vec<Rule>; 3]>,
    palettes: [Symbols; 3],
}

fn child<'a>(node: Node<'a, '_>, name: &str) -> &'a str {
    node.children()
        .find(|n| n.has_tag_name(name))
        .and_then(|n| n.text())
        .unwrap_or("")
}

fn attr_number<T: std::str::FromStr>(node: Node, name: &str) -> Result<T, String> {
    node.attribute(name)
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| format!("Invalid chart symbol attribute {name}"))
}

fn commands(instruction: &str) -> Vec<Command> {
    instruction
        .split(';')
        .filter_map(|s| {
            let (op, fields) = s.trim().split_once('(')?;
            let fields = fields.trim_end_matches(')');
            let mut args = Vec::new();
            let mut field = String::new();
            let mut quote = false;
            for c in fields.chars() {
                match c {
                    '\'' => quote = !quote,
                    ',' if !quote => args.push(std::mem::take(&mut field).trim().to_string()),
                    _ => field.push(c),
                }
            }
            args.push(field.trim().to_string());
            Some(Command {
                op: op.to_string(),
                args,
                literal: fields.starts_with('\''),
            })
        })
        .collect()
}

fn matches_code(code: &str, feature: &Feature) -> bool {
    let Some((field, expected)) = code.get(..6).zip(code.get(6..)) else {
        return false;
    };
    let actual = feature.attributes.get(field).filter(|v| !v.is_empty());
    if expected == "?" {
        return actual.is_none();
    }
    let Some(actual) = actual else { return false };
    if expected.is_empty() || actual == expected {
        return true;
    }
    if expected.contains(',') {
        return false;
    }
    actual.split(',').any(|v| v.trim() == expected)
        || actual
            .parse::<f64>()
            .ok()
            .zip(expected.parse::<f64>().ok())
            .is_some_and(|(a, b)| a == b)
}

impl Catalogue {
    fn load() -> Result<Self, String> {
        let xml = Document::parse(XML).map_err(|e| e.to_string())?;
        let mut rules = HashMap::<String, [Vec<Rule>; 3]>::new();
        let priorities = [
            "No data",
            "Group 1",
            "Area 1",
            "Area 2",
            "Point Symbol",
            "Line Symbol",
            "Area Symbol",
            "Routing",
            "Hazards",
            "Mariners",
        ];
        for node in xml.descendants().filter(|n| n.has_tag_name("lookup")) {
            let kind = match child(node, "table-name") {
                "Simplified" => 0,
                "Lines" => 1,
                "Plain" => 2,
                _ => continue,
            };
            let rule = Rule {
                priority: priorities
                    .iter()
                    .position(|p| *p == child(node, "disp-prio"))
                    .unwrap_or(5),
                base: child(node, "display-cat") == "Displaybase",
                codes: node
                    .children()
                    .filter(|n| n.has_tag_name("attrib-code"))
                    .filter_map(|n| n.text())
                    .map(str::to_owned)
                    .collect(),
                commands: commands(child(node, "instruction")),
            };
            rules
                .entry(node.attribute("name").unwrap_or("").to_string())
                .or_default()[kind]
                .push(rule);
        }
        for group in rules.values_mut() {
            for geometry in group {
                geometry.sort_by_key(|r| std::cmp::Reverse(r.codes.len()));
            }
        }
        let mut palettes: [Symbols; 3] = Default::default();
        let atlases: [&[u8]; 3] = [
            include_bytes!("../../portrayal/upstream/rastersymbols-day.png"),
            include_bytes!("../../portrayal/upstream/rastersymbols-dusk.png"),
            include_bytes!("../../portrayal/upstream/rastersymbols-dark.png"),
        ];
        for (index, name) in ["DAY_BRIGHT", "DUSK", "NIGHT"].into_iter().enumerate() {
            let table = xml
                .descendants()
                .find(|n| n.has_tag_name("color-table") && n.attribute("name") == Some(name))
                .ok_or("Missing chart color table")?;
            let palette = &mut palettes[index];
            for c in table.children().filter(|n| n.has_tag_name("color")) {
                palette.colors.insert(
                    c.attribute("name").unwrap_or("").to_owned(),
                    Color::from_rgba8(
                        attr_number(c, "r")?,
                        attr_number(c, "g")?,
                        attr_number(c, "b")?,
                        255,
                    ),
                );
            }
            let atlas = Pixmap::decode_png(atlases[index]).map_err(|e| e.to_string())?;
            for symbol in xml.descendants().filter(|n| n.has_tag_name("symbol")) {
                let Some(bitmap) = symbol.children().find(|n| n.has_tag_name("bitmap")) else {
                    continue;
                };
                let (Some(loc), Some(pivot)) = (
                    bitmap
                        .children()
                        .find(|n| n.has_tag_name("graphics-location")),
                    bitmap.children().find(|n| n.has_tag_name("pivot")),
                ) else {
                    continue;
                };
                let rect = IntRect::from_xywh(
                    attr_number(loc, "x")?,
                    attr_number(loc, "y")?,
                    attr_number(bitmap, "width")?,
                    attr_number(bitmap, "height")?,
                )
                .ok_or("Invalid symbol bounds")?;
                if let Some(image) = atlas.clone_rect(rect) {
                    let mut origin: (i32, i32) =
                        (attr_number(pivot, "x")?, attr_number(pivot, "y")?);
                    if origin == (i32::MIN, i32::MIN) {
                        origin = (image.width() as i32 / 2, image.height() as i32 / 2);
                    }
                    palette.glyphs.insert(
                        child(symbol, "name").to_owned(),
                        Sprite {
                            image,
                            pivot: origin,
                        },
                    );
                }
            }
        }
        let mut zip =
            zip::ZipArchive::new(Cursor::new(STYLE_LIBRARY)).map_err(|e| e.to_string())?;
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).map_err(|e| e.to_string())?;
            let name = file.name().map_err(|e| e.to_string())?;
            let Some((palette, asset)) = name
                .strip_prefix("enc-library-v1/symbols/")
                .and_then(|s| s.strip_suffix(".png"))
                .and_then(|s| s.split_once('_'))
            else {
                continue;
            };
            if !(asset.starts_with("pattern_") || asset.starts_with("line_")) {
                continue;
            }
            let index = match palette {
                "day" => 0,
                "dusk" => 1,
                "night" => 2,
                _ => continue,
            };
            let asset = asset.to_owned();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            palettes[index].tiles.insert(
                asset,
                Pixmap::decode_png(&bytes).map_err(|e| e.to_string())?,
            );
        }
        Ok(Self { rules, palettes })
    }

    pub fn get() -> Result<&'static Self, String> {
        static CATALOGUE: OnceLock<Result<Catalogue, String>> = OnceLock::new();
        CATALOGUE
            .get_or_init(Self::load)
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn symbols(&self, palette: Palette) -> &Symbols {
        &self.palettes[palette as usize]
    }

    pub fn lookup(&self, feature: &Feature) -> Option<&Rule> {
        let kind = match feature.geometry {
            Geometry::Point(_) => 0,
            Geometry::Line(_) => 1,
            Geometry::Polygon(_) => 2,
        };
        self.rules.get(&feature.class)?[kind]
            .iter()
            .find(|r| r.codes.iter().all(|c| matches_code(c, feature)))
    }
}
