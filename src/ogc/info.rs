//! GetFeatureInfo KVP options and serializers shared by WMS and WMTS.
use super::{escape, Error, Query, Result, Version};
use crate::render::identify::{CellBox, Hit};
use serde_json::{json, Value};
use std::fmt::Write;

pub const FORMATS: [&str; 4] = [
    "application/json",
    "text/plain",
    "text/html",
    "application/vnd.ogc.gml",
];

#[derive(Debug)]
pub struct Request {
    pub layers: Vec<String>,
    pub i: u32,
    pub j: u32,
    pub count: usize,
    pub buffer: u32,
    pub format: &'static str,
}
impl Request {
    pub(super) fn parse(
        q: &Query,
        v: Version,
        layers: &[&str],
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let tile = v == Version::Wmts;
        let names = if tile {
            layers.to_vec()
        } else {
            q.required("QUERY_LAYERS")?.split(',').collect()
        };
        if names.iter().any(|k| k.is_empty() || !layers.contains(k)) {
            return Err(Error::new(
                "LayerNotDefined",
                "QUERY_LAYERS",
                "Query layers must belong to the requested map",
            ));
        }
        let mut query = Vec::new();
        for name in names {
            if !query.iter().any(|n| n == name) {
                query.push(name.to_owned());
            }
        }
        let key = if tile { "INFOFORMAT" } else { "INFO_FORMAT" };
        let raw = q.required(key)?;
        let format = FORMATS
            .into_iter()
            .find(|s| s.eq_ignore_ascii_case(raw))
            .ok_or_else(|| {
                Error::new(
                    if tile {
                        "InvalidParameterValue"
                    } else {
                        "InvalidFormat"
                    },
                    key,
                    "Unsupported feature information format",
                )
            })?;
        let (x, y) = if v == Version::Wms111 {
            ("X", "Y")
        } else {
            ("I", "J")
        };
        let pixel = |k, limit| {
            let raw = q.required(k)?;
            raw.parse::<u32>()
                .ok()
                .filter(|p| *p < limit)
                .ok_or_else(|| {
                    Error::new(
                        if tile {
                            "PointIJOutOfRange"
                        } else {
                            "InvalidPoint"
                        },
                        k,
                        "Pixel outside the requested image",
                    )
                })
        };
        let count = q
            .get("FEATURE_COUNT")
            .unwrap_or("1")
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=50).contains(n))
            .ok_or_else(|| Error::invalid("FEATURE_COUNT"))?;
        let buffer = q
            .get("BUFFER")
            .unwrap_or("8")
            .parse::<u32>()
            .ok()
            .filter(|n| *n <= 32)
            .ok_or_else(|| Error::invalid("BUFFER"))?;
        Ok(Self {
            layers: query,
            i: pixel(x, width)?,
            j: pixel(y, height)?,
            count,
            buffer,
            format,
        })
    }
}

// Escape both element and text contexts. XML 1.0 excludes most control bytes.
fn markup(text: &str) -> String {
    escape(&text.chars().filter(|c|matches!(*c,'\n'|'\t'|'\r'|'\u{20}'..='\u{d7ff}'|'\u{e000}'..='\u{fffd}'|'\u{10000}'..='\u{10ffff}')).collect::<String>())
}

pub fn encode(
    format: &str,
    location: [f64; 2],
    hits: &[Hit],
    warnings: &[String],
    boxes: &[CellBox<'_>],
) -> Vec<u8> {
    if format == "application/json" {
        let features: Vec<_> = hits
            .iter()
            .map(|h| {
                let geometry = h.point.map(|p| json!({"type":"Point","coordinates":p}));
                json!({"type":"Feature","geometry":geometry,"properties":h})
            })
            .collect();
        let mut result = json!({"type":"FeatureCollection","query":location,"warnings":warnings,"features":features});
        if !boxes.is_empty() {
            result["cell_boxes"] = json!(boxes);
        }
        return serde_json::to_vec(&result).unwrap();
    }
    let html = format == "text/html";
    let gml = format == "application/vnd.ogc.gml";
    let [x, y] = location;
    let mut out = String::new();
    if html {
        write!(out,r#"<!doctype html><meta charset="utf-8"><title>Chart objects</title><h1>Chart objects</h1><p>{x:.6}, {y:.6}</p>"#).unwrap();
    } else if gml {
        write!(out,r#"<?xml version="1.0" encoding="UTF-8"?><gml:FeatureCollection xmlns:gml="http://www.opengis.net/gml" xmlns:enc="urn:rustmap:enc"><gml:description>Query {x:.6}, {y:.6}"#).unwrap();
    } else {
        writeln!(out, "Query (longitude, latitude) {x:.6}, {y:.6}").unwrap();
    }
    for warning in warnings {
        if html {
            write!(out, "<p><strong>{}</strong></p>", markup(warning)).unwrap();
        } else if gml {
            write!(out, " &#10;{}", markup(warning)).unwrap();
        } else {
            writeln!(out, "{warning}").unwrap();
        }
    }
    if gml {
        out.push_str("</gml:description>");
    }
    if hits.is_empty() && !gml {
        out.push_str(if html {
            "<p>No matching chart objects.</p>"
        } else {
            "No matching chart objects.\n"
        });
    }
    for (i, h) in hits.iter().enumerate() {
        if html {
            write!(out, "<h2>{}</h2><table>", markup(&h.class)).unwrap();
        } else if gml {
            write!(out, r#"<gml:featureMember><enc:object fid="enc.{i}">"#).unwrap();
        } else {
            writeln!(out, "\n[{}]", h.class).unwrap();
        }
        let mut values = serde_json::to_value(h).unwrap();
        if let Some([x, y]) = h.point {
            if gml {
                write!(out,r#"<enc:position><gml:Point srsName="EPSG:4326"><gml:coordinates>{x},{y}</gml:coordinates></gml:Point></enc:position>"#).unwrap();
            } else {
                values["longitude"] = json!(x);
                values["latitude"] = json!(y);
            }
        }
        for (k, v) in values.as_object().unwrap() {
            let value = match v {
                Value::String(s) => s.clone(),
                _ => v.to_string(),
            };
            if html {
                write!(
                    out,
                    "<tr><th>{}</th><td>{}</td></tr>",
                    markup(k),
                    markup(&value)
                )
                .unwrap();
            } else if gml {
                if k.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    write!(out, "<enc:{k}>{}</enc:{k}>", markup(&value)).unwrap();
                } else {
                    write!(
                        out,
                        r#"<enc:field name="{}">{}</enc:field>"#,
                        markup(k),
                        markup(&value)
                    )
                    .unwrap();
                }
            } else {
                writeln!(out, "{k} = {value}").unwrap();
            }
        }
        if html {
            out.push_str("</table>");
        } else if gml {
            out.push_str("</enc:object></gml:featureMember>");
        }
    }
    if gml {
        out.push_str("</gml:FeatureCollection>");
    }
    out.into_bytes()
}
