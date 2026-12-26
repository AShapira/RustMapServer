use super::{escape, Version, LAST_ZOOM, WEB_EDGE};
use std::fmt::Write;

#[derive(Clone, Copy)]
pub struct Layer<'a> {
    pub name: &'a str,
    pub title: &'a str,
    pub bounds: [f64; 4],
    pub queryable: bool,
    pub basemap: bool,
}

impl Layer<'_> {
    fn styles<'a>(
        &self,
        profiles: &'a crate::presentation::Presentation,
    ) -> impl Iterator<Item = &'a str> {
        let named = (!self.basemap).then_some(profiles);
        ["day", "dusk", "night"].into_iter().chain(
            named
                .into_iter()
                .flat_map(|p| p.profiles.keys().map(String::as_str)),
        )
    }
}

pub fn document(
    v: Version,
    layers: &[Layer],
    base: &str,
    profiles: &crate::presentation::Presentation,
) -> String {
    let title = if layers.iter().any(|l| l.basemap) {
        "RustMapServer maps"
    } else if v == Version::Wmts {
        "Electronic navigational chart tiles"
    } else {
        "Electronic navigational charts"
    };
    if v == Version::Wmts {
        return wmts(layers, base, profiles, title);
    }
    let modern = v == Version::Wms130;
    let root = if modern {
        "WMS_Capabilities"
    } else {
        "WMT_MS_Capabilities"
    };
    let resource = format!(
        r#"<OnlineResource xmlns:xlink="http://www.w3.org/1999/xlink" xlink:type="simple" xlink:href="{}wms?"/>"#,
        escape(base)
    );
    let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    if modern {
        xml.push_str(r#"<WMS_Capabilities version="1.3.0" xmlns="http://www.opengis.net/wms" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:schemaLocation="http://www.opengis.net/wms https://schemas.opengis.net/wms/1.3.0/capabilities_1_3_0.xsd">"#);
    } else {
        xml.push_str(r#"<!DOCTYPE WMT_MS_Capabilities SYSTEM "https://schemas.opengis.net/wms/1.1.1/WMS_MS_Capabilities.dtd"><WMT_MS_Capabilities version="1.1.1">"#);
    }
    let service = if modern { "WMS" } else { "OGC:WMS" };
    write!(xml,"<Service><Name>{service}</Name><Title>{title}</Title>{resource}<Fees>none</Fees><AccessConstraints>Chart supplier and installation terms apply</AccessConstraints>").unwrap();
    if modern {
        xml.push_str("<MaxWidth>4096</MaxWidth><MaxHeight>4096</MaxHeight>");
    }
    xml.push_str("</Service><Capability><Request>");
    let cap_format = if modern {
        "text/xml"
    } else {
        "application/vnd.ogc.wms_xml"
    };
    for (op, fmt) in [("GetCapabilities", cap_format), ("GetMap", "image/png")] {
        write!(xml,"<{op}><Format>{fmt}</Format><DCPType><HTTP><Get>{resource}</Get></HTTP></DCPType></{op}>").unwrap();
    }
    if layers.iter().any(|l| l.queryable) {
        xml.push_str("<GetFeatureInfo>");
        for fmt in super::info::FORMATS {
            write!(xml, "<Format>{fmt}</Format>").unwrap();
        }
        write!(
            xml,
            "<DCPType><HTTP><Get>{resource}</Get></HTTP></DCPType></GetFeatureInfo>"
        )
        .unwrap();
    }
    let err_format = if modern {
        "XML"
    } else {
        "application/vnd.ogc.se_xml"
    };
    write!(xml,"</Request><Exception><Format>{err_format}</Format></Exception><Layer><Title>{title}</Title>").unwrap();
    let crs = if modern { "CRS" } else { "SRS" };
    for code in ["EPSG:4326", "EPSG:3857", "CRS:84"] {
        write!(xml, "<{crs}>{code}</{crs}>").unwrap();
    }
    for layer in layers {
        let [w, s, e, n] = layer.bounds;
        write!(
            xml,
            r#"<Layer queryable="{}"><Name>{}</Name><Title>{}</Title>"#,
            u8::from(layer.queryable),
            escape(layer.name),
            escape(layer.title)
        )
        .unwrap();
        if modern {
            write!(xml,"<EX_GeographicBoundingBox><westBoundLongitude>{w}</westBoundLongitude><eastBoundLongitude>{e}</eastBoundLongitude><southBoundLatitude>{s}</southBoundLatitude><northBoundLatitude>{n}</northBoundLatitude></EX_GeographicBoundingBox>").unwrap();
        } else {
            write!(
                xml,
                r#"<LatLonBoundingBox minx="{w}" miny="{s}" maxx="{e}" maxy="{n}"/>"#
            )
            .unwrap();
        }
        let merc_x = |lon: f64| lon * WEB_EDGE / 180.0;
        let merc_y = |lat: f64| {
            lat.clamp(-85.05112878, 85.05112878)
                .to_radians()
                .tan()
                .asinh()
                * 6_378_137.0
        };
        let boxes = [
            (
                "EPSG:4326",
                if modern { [s, w, n, e] } else { [w, s, e, n] },
            ),
            ("CRS:84", [w, s, e, n]),
            ("EPSG:3857", [merc_x(w), merc_y(s), merc_x(e), merc_y(n)]),
        ];
        for (code, [x1, y1, x2, y2]) in boxes {
            write!(
                xml,
                r#"<BoundingBox {crs}="{code}" minx="{x1}" miny="{y1}" maxx="{x2}" maxy="{y2}"/>"#
            )
            .unwrap();
        }
        for style in layer.styles(profiles) {
            write!(
                xml,
                "<Style><Name>{style}</Name><Title>{style}</Title></Style>"
            )
            .unwrap();
        }
        xml.push_str("</Layer>");
    }
    write!(xml, "</Layer></Capability></{root}>").unwrap();
    xml
}

fn wmts(
    layers: &[Layer],
    base: &str,
    profiles: &crate::presentation::Presentation,
    title: &str,
) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Capabilities xmlns="http://www.opengis.net/wmts/1.0" xmlns:ows="http://www.opengis.net/ows/1.1" xmlns:xlink="http://www.w3.org/1999/xlink" version="1.0.0"><ows:ServiceIdentification><ows:Title>{title}</ows:Title><ows:ServiceType>OGC WMTS</ows:ServiceType><ows:ServiceTypeVersion>1.0.0</ows:ServiceTypeVersion></ows:ServiceIdentification><ows:OperationsMetadata>"#,
    );
    for op in ["GetCapabilities", "GetTile", "GetFeatureInfo"] {
        if op == "GetFeatureInfo" && !layers.iter().any(|l| l.queryable) {
            continue;
        }
        write!(xml,r#"<ows:Operation name="{op}"><ows:DCP><ows:HTTP><ows:Get xlink:href="{}wmts?"><ows:Constraint name="GetEncoding"><ows:AllowedValues><ows:Value>KVP</ows:Value></ows:AllowedValues></ows:Constraint></ows:Get></ows:HTTP></ows:DCP></ows:Operation>"#,escape(base)).unwrap();
    }
    xml.push_str("</ows:OperationsMetadata><Contents>");
    for layer in layers {
        let [w, s, e, n] = layer.bounds;
        write!(xml,"<Layer><ows:Title>{}</ows:Title><ows:WGS84BoundingBox><ows:LowerCorner>{w} {s}</ows:LowerCorner><ows:UpperCorner>{e} {n}</ows:UpperCorner></ows:WGS84BoundingBox><ows:Identifier>{}</ows:Identifier>",escape(layer.title),escape(layer.name)).unwrap();
        for style in layer.styles(profiles) {
            write!(
                xml,
                r#"<Style isDefault="{}"><ows:Identifier>{style}</ows:Identifier></Style>"#,
                style == "day"
            )
            .unwrap();
        }
        xml.push_str("<Format>image/png</Format>");
        if layer.queryable {
            for fmt in super::info::FORMATS {
                write!(xml, "<InfoFormat>{fmt}</InfoFormat>").unwrap();
            }
        }
        xml.push_str("<TileMatrixSetLink><TileMatrixSet>WebMercatorQuad</TileMatrixSet></TileMatrixSetLink></Layer>");
    }
    xml.push_str("<TileMatrixSet><ows:Identifier>WebMercatorQuad</ows:Identifier><ows:SupportedCRS>urn:ogc:def:crs:EPSG::3857</ows:SupportedCRS><WellKnownScaleSet>urn:ogc:def:wkss:OGC:1.0:GoogleMapsCompatible</WellKnownScaleSet>");
    for z in 0..=LAST_ZOOM {
        let n = 1u32 << z;
        let scale = 2.0 * WEB_EDGE / (256.0 * f64::from(n) * 0.00028);
        write!(xml,"<TileMatrix><ows:Identifier>{z}</ows:Identifier><ScaleDenominator>{scale}</ScaleDenominator><TopLeftCorner>-{WEB_EDGE} {WEB_EDGE}</TopLeftCorner><TileWidth>256</TileWidth><TileHeight>256</TileHeight><MatrixWidth>{n}</MatrixWidth><MatrixHeight>{n}</MatrixHeight></TileMatrix>").unwrap();
    }
    xml.push_str("</TileMatrixSet></Contents></Capabilities>");
    xml
}
