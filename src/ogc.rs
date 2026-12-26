mod capabilities;
pub mod info;
pub use capabilities::{document, Layer};

use crate::presentation::{DisplaySettings, Presentation};
use crate::render::{Crs, Divisions, Map, Palette};
use std::collections::HashMap;
use std::sync::Arc;

pub const OPEN: &str = "enc";
pub const TEST: &str = "enc_s63_test";
pub const WEB_EDGE: f64 = 20_037_508.342_789_244;
pub const LAST_ZOOM: u32 = 22;
const MAX_DIMENSION: u32 = 4096;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Version {
    Wms111,
    Wms130,
    Wmts,
}
impl Version {
    pub fn number(self) -> &'static str {
        match self {
            Self::Wms111 => "1.1.1",
            Self::Wms130 => "1.3.0",
            Self::Wmts => "1.0.0",
        }
    }
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[derive(Debug)]
pub struct Error {
    pub code: &'static str,
    pub detail: &'static str,
    pub locator: &'static str,
}
impl Error {
    pub fn new(code: &'static str, locator: &'static str, detail: &'static str) -> Self {
        Self {
            code,
            detail,
            locator,
        }
    }
    fn invalid(key: &'static str) -> Self {
        Self::new("InvalidParameterValue", key, "Invalid parameter value")
    }
    pub fn xml(&self, v: Version) -> String {
        if v == Version::Wmts {
            format!(
                r#"<?xml version="1.0"?><ows:ExceptionReport xmlns:ows="http://www.opengis.net/ows/1.1" version="1.0.0"><ows:Exception exceptionCode="{}" locator="{}"><ows:ExceptionText>{}</ows:ExceptionText></ows:Exception></ows:ExceptionReport>"#,
                self.code, self.locator, self.detail
            )
        } else {
            let ns = if v == Version::Wms130 {
                r#" xmlns="http://www.opengis.net/ogc""#
            } else {
                ""
            };
            format!(
                r#"<?xml version="1.0"?><ServiceExceptionReport version="{}"{}><ServiceException code="{}">{}</ServiceException></ServiceExceptionReport>"#,
                v.number(),
                ns,
                self.code,
                self.detail
            )
        }
    }
}

type Result<T> = std::result::Result<T, Error>;
pub struct Query(HashMap<String, String>);
impl Query {
    pub fn parse(raw: &str) -> Result<Self> {
        let mut result = HashMap::new();
        for (k, v) in form_urlencoded::parse(raw.as_bytes()) {
            if result
                .insert(k.to_ascii_uppercase(), v.into_owned())
                .is_some()
            {
                return Err(Error::new(
                    "InvalidParameterValue",
                    "",
                    "Duplicate request parameter",
                ));
            }
        }
        Ok(Self(result))
    }
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }
    fn required(&self, key: &'static str) -> Result<&str> {
        self.get(key).ok_or(Error::new(
            "MissingParameterValue",
            key,
            "Missing required parameter",
        ))
    }
    pub fn version(&self, tile: bool) -> Version {
        if tile {
            return Version::Wmts;
        }
        let requested = self.get("VERSION").and_then(|v| {
            let parts: Vec<u32> = v
                .split('.')
                .map(str::parse)
                .collect::<std::result::Result<_, _>>()
                .ok()?;
            <[u32; 3]>::try_from(parts).ok()
        });
        if requested.is_some_and(|v| v < [1, 3, 0]) {
            Version::Wms111
        } else {
            Version::Wms130
        }
    }
}

pub struct Style {
    pub basemap: bool,
    pub overview: bool,
    pub divisions: Option<Divisions>,
    pub palette: Palette,
    pub settings: Arc<DisplaySettings>,
}

const OVERLAYS: [&str; 4] = [
    "ENC_OVERVIEW_LAND_BORDERS",
    "ENC_OVERVIEW_MARITIME_BORDERS",
    "ENC_OVERVIEW_COUNTRY_NAMES",
    "ENC_OVERVIEW_CITIES",
];

pub(crate) fn overview_parameter(key: &str) -> bool {
    key == "ENC_OVERVIEW" || OVERLAYS.contains(&key)
}

fn overview_options(q: &Query) -> Result<(bool, Option<Divisions>)> {
    let flag = |key, default| match q.get(key).map(str::to_ascii_lowercase).as_deref() {
        None => Ok(default),
        Some("true" | "1") => Ok(true),
        Some("false" | "0") => Ok(false),
        _ => Err(Error::invalid(key)),
    };
    let enabled = flag("ENC_OVERVIEW", false)?;
    if !OVERLAYS.iter().any(|k| q.get(k).is_some()) {
        return Ok((enabled, None));
    }
    // A standalone basemap also accepts the switches without chart overview.
    // Check availability once all requested layers have been resolved.
    let [land, maritime, countries, cities] = OVERLAYS.map(|k| flag(k, true));
    Ok((
        enabled,
        Some(Divisions {
            land: land?,
            maritime: maritime?,
            countries: countries?,
            cities: cities?,
        }),
    ))
}
pub enum Operation {
    Capabilities,
    Picture {
        map: Map,
        layers: Vec<(String, Style)>,
        tile: Option<Tile>,
        info: Option<info::Request>,
    },
}
#[derive(Clone, Copy)]
pub struct Tile {
    pub row: u32,
    pub col: u32,
    pub zoom: u32,
}

impl Tile {
    /// A shared 2x2 label layout and a 64-pixel gutter for public chart tiles.
    pub fn metatile(&self, requested: &Map) -> (Map, u32, u32) {
        if self.zoom == 0 {
            return (requested.clone(), 0, 0);
        }
        let size = 2.0 * WEB_EDGE / (256.0 * f64::from(1u32 << self.zoom));
        let x = 64 + 256 * (self.col % 2);
        let y = 64 + 256 * (self.row % 2);
        let left = -WEB_EDGE + (f64::from(self.col / 2) * 512.0 - 64.0) * size;
        let top = WEB_EDGE - (f64::from(self.row / 2) * 512.0 - 64.0) * size;
        let mut map = requested.clone();
        map.bbox = [left, top - 640.0 * size, left + 640.0 * size, top];
        map.width = 640;
        map.height = 640;
        (map, x, y)
    }
}
fn style(
    name: &str,
    wmts: bool,
    basemap: bool,
    q: &Query,
    profiles: &Presentation,
    today: chrono::NaiveDate,
) -> Result<Style> {
    let mut profile = q.get("ENC_PROFILE");
    let palette = match name {
        "" | "default" | "day" => Palette::Day,
        "dusk" => Palette::Dusk,
        "night" => Palette::Night,
        id if !basemap && profiles.profiles.contains_key(id) => {
            if profile.is_some() {
                return Err(Error::invalid("ENC_PROFILE"));
            }
            profile = Some(id);
            Palette::Day
        }
        _ if wmts => return Err(Error::invalid("STYLE")),
        _ => {
            return Err(Error::new(
                "StyleNotDefined",
                "STYLES",
                "Unknown chart style",
            ))
        }
    };
    let settings = profiles
        .resolve(profile, &q.0, today)
        .map_err(|reason| Error::new("InvalidParameterValue", "ENC", reason))?;
    let (overview, divisions) = overview_options(q)?;
    Ok(Style {
        basemap,
        overview,
        divisions,
        palette,
        // Keep chart profiles and the viewing date out of basemap tile keys.
        settings: Arc::new(if basemap {
            DisplaySettings::default()
        } else {
            settings
        }),
    })
}
pub fn operation(
    q: &Query,
    v: Version,
    profiles: &Presentation,
    basemap: Option<&str>,
) -> Result<Operation> {
    let tile = v == Version::Wmts;
    let request = q.required("REQUEST")?;
    let caps = request.eq_ignore_ascii_case("GetCapabilities");
    if let Some(service) = q.get("SERVICE") {
        if !service.eq_ignore_ascii_case(if tile { "WMTS" } else { "WMS" }) {
            return Err(Error::invalid("SERVICE"));
        }
    } else if caps || tile {
        return Err(Error::new(
            "MissingParameterValue",
            "SERVICE",
            "Missing SERVICE",
        ));
    }
    if caps {
        if tile
            && q.get("ACCEPTVERSIONS")
                .is_some_and(|values| !values.split(',').any(|s| s.trim() == "1.0.0"))
        {
            return Err(Error::new(
                "VersionNegotiationFailed",
                "ACCEPTVERSIONS",
                "No supported version requested",
            ));
        }
        return Ok(Operation::Capabilities);
    }
    if q.required("VERSION")? != v.number() {
        return Err(Error::invalid("VERSION"));
    }
    let identify = request.eq_ignore_ascii_case("GetFeatureInfo");
    if tile && (identify || request.eq_ignore_ascii_case("GetTile")) {
        return tile_request(q, identify, profiles, basemap);
    }
    if !tile && (identify || request.eq_ignore_ascii_case("GetMap")) {
        return map_request(q, v, identify, profiles, basemap);
    }
    Err(Error::new(
        "OperationNotSupported",
        "REQUEST",
        "Unsupported operation",
    ))
}

fn tile_request(
    q: &Query,
    identify: bool,
    profiles: &Presentation,
    basemap: Option<&str>,
) -> Result<Operation> {
    if q.required("TILEMATRIXSET")? != "WebMercatorQuad" {
        return Err(Error::invalid("TILEMATRIXSET"));
    }
    let zoom: u32 = q
        .required("TILEMATRIX")?
        .parse()
        .map_err(|_| Error::invalid("TILEMATRIX"))?;
    if zoom > LAST_ZOOM {
        return Err(Error::invalid("TILEMATRIX"));
    }
    let count = 1u32 << zoom;
    let index = |key| -> Result<u32> {
        let value = q.required(key)?.parse().map_err(|_| Error::invalid(key))?;
        if value >= count {
            return Err(Error::new(
                "TileOutOfRange",
                key,
                "Tile outside the selected matrix",
            ));
        }
        Ok(value)
    };
    let row = index("TILEROW")?;
    let col = index("TILECOL")?;
    let span = 2.0 * WEB_EDGE / f64::from(count);
    let left = -WEB_EDGE + f64::from(col) * span;
    let top = WEB_EDGE - f64::from(row) * span;
    // Some KVP clients omit the image format for feature queries.
    let image_format = if identify {
        q.get("FORMAT").unwrap_or("image/png")
    } else {
        q.required("FORMAT")?
    };
    if !image_format.eq_ignore_ascii_case("image/png") {
        return Err(Error::invalid("FORMAT"));
    }
    let layer = q.required("LAYER")?;
    let style = style(
        q.required("STYLE")?,
        true,
        Some(layer) == basemap,
        q,
        profiles,
        chrono::Utc::now().date_naive(),
    )?;
    let info = identify
        .then(|| info::Request::parse(q, Version::Wmts, &[layer], 256, 256))
        .transpose()?;
    Ok(Operation::Picture {
        map: Map {
            bbox: [left, top - span, left + span, top],
            width: 256,
            height: 256,
            crs: Crs::Mercator,
            palette: style.palette,
            settings: style.settings.clone(),
            background: None,
        },
        info,
        layers: vec![(layer.into(), style)],
        tile: Some(Tile { row, col, zoom }),
    })
}

fn map_request(
    q: &Query,
    v: Version,
    identify: bool,
    profiles: &Presentation,
    basemap: Option<&str>,
) -> Result<Operation> {
    let srs = if v == Version::Wms130 { "CRS" } else { "SRS" };
    let proj = q.required(srs)?.to_ascii_uppercase();
    let crs = match proj.as_str() {
        "EPSG:4326" | "CRS:84" => Crs::Geographic,
        "EPSG:3857" => Crs::Mercator,
        _ => {
            return Err(Error::new(
                if v == Version::Wms130 {
                    "InvalidCRS"
                } else {
                    "InvalidSRS"
                },
                srs,
                "Unsupported coordinate reference system",
            ))
        }
    };
    let coords: Vec<_> = q
        .required("BBOX")?
        .split(',')
        .map(|s| s.trim().parse::<f64>().map_err(|_| Error::invalid("BBOX")))
        .collect::<Result<_>>()?;
    let mut bbox: [f64; 4] = coords.try_into().map_err(|_| Error::invalid("BBOX"))?;
    if v == Version::Wms130 && proj == "EPSG:4326" {
        bbox.swap(0, 1);
        bbox.swap(2, 3);
    }
    if !bbox.iter().all(|x| x.is_finite()) || bbox[2] <= bbox[0] || bbox[3] <= bbox[1] {
        return Err(Error::invalid("BBOX"));
    }
    let valid = match crs {
        Crs::Geographic => {
            bbox[0] >= -360.0
                && bbox[2] <= 360.0
                && bbox[2] - bbox[0] <= 360.0000001
                && bbox[1] >= -90.0
                && bbox[3] <= 90.0
        }
        Crs::Mercator => bbox.iter().all(|v| v.abs() <= WEB_EDGE * 3.01),
    };
    if !valid
        || !(1.0 / (bbox[2] - bbox[0])).is_finite()
        || !(1.0 / (bbox[3] - bbox[1])).is_finite()
    {
        return Err(Error::invalid("BBOX"));
    }
    let dimension = |key| -> Result<u32> {
        let n: u32 = q.required(key)?.parse().map_err(|_| Error::invalid(key))?;
        if n == 0 || n > MAX_DIMENSION {
            return Err(Error::invalid(key));
        }
        Ok(n)
    };
    let width = dimension("WIDTH")?;
    let height = dimension("HEIGHT")?;
    if !q.required("FORMAT")?.eq_ignore_ascii_case("image/png") {
        return Err(Error::new(
            "InvalidFormat",
            "FORMAT",
            "Supported map format is image/png",
        ));
    }
    let layer_names: Vec<_> = q.required("LAYERS")?.split(',').collect();
    if layer_names.len() > 4 || layer_names.contains(&"") {
        return Err(Error::invalid("LAYERS"));
    }
    let style_arg = q.get("STYLES").unwrap_or("");
    let styles: Vec<_> = if style_arg.is_empty() {
        vec![""; layer_names.len()]
    } else {
        style_arg.split(',').collect()
    };
    if styles.len() != layer_names.len() {
        return Err(Error::invalid("STYLES"));
    }
    let today = chrono::Utc::now().date_naive();
    let layers: Vec<_> = layer_names
        .iter()
        .zip(styles)
        .map(|(&name, id)| {
            Ok((
                name.to_string(),
                style(id, false, Some(name) == basemap, q, profiles, today)?,
            ))
        })
        .collect::<Result<_>>()?;
    let color = q.get("BGCOLOR").unwrap_or("0xFFFFFF");
    let digits = color
        .strip_prefix("0x")
        .or_else(|| color.strip_prefix("0X"))
        .ok_or(Error::invalid("BGCOLOR"))?;
    if digits.len() != 6 || !digits.as_bytes().iter().all(u8::is_ascii_hexdigit) {
        return Err(Error::invalid("BGCOLOR"));
    }
    let rgb = u32::from_str_radix(digits, 16)
        .map_err(|_| Error::invalid("BGCOLOR"))?
        .to_be_bytes();
    let background = match q
        .get("TRANSPARENT")
        .unwrap_or("FALSE")
        .to_ascii_uppercase()
        .as_str()
    {
        "TRUE" => None,
        "FALSE" => Some([rgb[1], rgb[2], rgb[3]]),
        _ => return Err(Error::invalid("TRANSPARENT")),
    };
    Ok(Operation::Picture {
        map: Map {
            bbox,
            width,
            height,
            crs,
            palette: layers[0].1.palette,
            settings: layers[0].1.settings.clone(),
            background,
        },
        layers,
        info: identify
            .then(|| info::Request::parse(q, v, &layer_names, width, height))
            .transpose()?,
        tile: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(raw: &str) -> Map {
        let query = Query::parse(raw).unwrap();
        let Operation::Picture { map, .. } =
            operation(&query, query.version(false), &Presentation::default(), None).unwrap()
        else {
            panic!("expected GetMap")
        };
        map
    }

    #[test]
    fn axes_depend_on_version_and_crs() {
        let args = "request=GetMap&width=32&height=20&layers=enc&styles=&format=image/png";
        let a = map(&format!(
            "{args}&VERSION=1.1.1&SRS=EPSG:4326&BBOX=4,50,6,51"
        ));
        let b = map(&format!(
            "{args}&VERSION=1.3.0&CRS=EPSG:4326&BBOX=50,4,51,6"
        ));
        let c = map(&format!("{args}&VERSION=1.3.0&CRS=CRS:84&BBOX=4,50,6,51"));
        assert_eq!(a.bbox, b.bbox);
        assert_eq!(a.bbox, c.bbox);
    }

    #[test]
    fn capabilities_version_negotiation_and_ambiguous_keys() {
        assert_eq!(
            Query::parse("VERSION=1.2.0").unwrap().version(false),
            Version::Wms111
        );
        assert_eq!(
            Query::parse("VERSION=1.11.0").unwrap().version(false),
            Version::Wms130
        );
        assert!(Query::parse("LaYeRs=enc&layers=enc_s63_test").is_err());
    }

    #[test]
    fn neighboring_tiles_use_one_label_layout() {
        let tile_map = |col| {
            let q=Query::parse(&format!("service=WMTS&request=GetTile&version=1.0.0&layer=enc&style=day&format=image/png&tilematrixset=WebMercatorQuad&tilematrix=14&tilerow=6010&tilecol={col}")).unwrap();
            let Operation::Picture {
                map,
                tile: Some(tile),
                ..
            } = operation(&q, Version::Wmts, &Presentation::default(), None).unwrap()
            else {
                panic!("expected tile")
            };
            tile.metatile(&map)
        };
        let (a, x, y) = tile_map(11846);
        let (b, xx, yy) = tile_map(11847);
        assert_eq!(a.bbox, b.bbox);
        assert_eq!(y, yy);
        assert_eq!(xx - x, 256);
    }
}
