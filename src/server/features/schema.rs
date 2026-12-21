//! Self-contained OpenAPI definition, including deployments without internet access.
use super::{query, GEO, JSON};
use serde_json::{json, Value};

fn reference(name: &str) -> Value {
    json!({"$ref":format!("#/components/schemas/{name}")})
}

fn op(summary: &str, schema: &str, content: &str, mut parameters: Vec<Value>) -> Value {
    parameters.push(
        json!({"name":"f","in":"query","schema":{"type":"string","enum":["json","geojson"]}}),
    );
    json!({"get":{
        "summary":summary,"parameters":parameters,
        "responses":{
            "200":{"description":summary,"content":{(content):{"schema":reference(schema)}}},
            "400":{"description":"Unknown or invalid parameter"},
            "404":{"description":"Unknown collection or feature"},
            "406":{"description":"No acceptable representation"},
            "503":{"description":"Busy or chart data unavailable"}
        }
    }})
}

pub(super) fn openapi(root: &str) -> Value {
    let collection =
        json!({"name":"collectionId","in":"path","required":true,"schema":{"type":"string"}});
    let id = json!({"name":"featureId","in":"path","required":true,"schema":{"type":"string"}});
    let filters = vec![
        collection.clone(),
        json!({"name":"limit","in":"query","required":false,"style":"form","explode":false,"schema":{"type":"integer","minimum":1,"default":query::DEFAULT,"maximum":query::MAX}}),
        json!({"name":"bbox","in":"query","description":"CRS84 west,south,east,north or CRS84h west,south,minHeight,east,north,maxHeight. Charts use 2D geometry.",
            "required":false,"style":"form","explode":false,"schema":{"type":"array","items":{"type":"number"},"minItems":4,"maxItems":6,
                "oneOf":[{"minItems":4,"maxItems":4},{"minItems":6,"maxItems":6}]}}),
        json!({"name":"datetime","in":"query","required":false,"style":"form","explode":false,"description":"RFC 3339 instant or interval. All chart objects are temporally unbounded.","schema":{"type":"string"}}),
        json!({"name":"nameContains","in":"query","description":"Literal case-insensitive substring of OBJNAM or NOBJNM.","schema":{"type":"string"}}),
        json!({"name":"cursor","in":"query","description":"Continuation from the previous response's next link.","schema":{"type":"string"}}),
    ];
    let links = json!({"type":"array","items":{"type":"object","required":["href","rel","type"],
        "properties":{"href":{"type":"string","format":"uri"},"rel":{"type":"string"},"type":{"type":"string"}}}});
    let paths = json!({
        "/":op("S-57 feature service","Landing",JSON,vec![]),
        "/conformance":op("Declared conformance classes","Conformance",JSON,vec![]),
        "/collections":op("Available chart object types","Collections",JSON,vec![]),
        "/collections/{collectionId}":op("Object type and chart extent","Collection",JSON,vec![collection.clone()]),
        "/collections/{collectionId}/items":op("Search chart objects","Page",GEO,filters),
        "/collections/{collectionId}/items/{featureId}":op("One chart object","Feature",GEO,vec![collection,id])
    });
    json!({"openapi":"3.0.3","info":{"title":"RustMapServer S-57 features","version":env!("CARGO_PKG_VERSION")},
        "servers":[{"url":root}],"paths":paths,
        "components":{"schemas":{
            "Landing":{"type":"object","required":["links"],"properties":{"title":{"type":"string"},"links":links}},
            "Conformance":{"type":"object","required":["conformsTo"],"properties":{"conformsTo":{"type":"array","items":{"type":"string","format":"uri"}}}},
            "Collections":{"type":"object","required":["collections","links"],"properties":{
                "links":links,"collections":{"type":"array","items":reference("Collection")}}},
            "Collection":{"type":"object","required":["id","links"],"properties":{
                "id":{"type":"string"},"links":links,"title":{"type":"string"},"itemType":{"type":"string"},
                "extent":{"type":"object"},"class":{"type":"string"},"layer":{"type":"string"}}},
            "Page":{"type":"object","required":["type","features","links"],"properties":{
                "type":{"type":"string","enum":["FeatureCollection"]},"numberReturned":{"type":"integer"},
                "links":links,"features":{"type":"array","items":reference("Feature")}}},
            "Feature":{"type":"object","required":["type","id","geometry","properties"],"properties":{
                "type":{"type":"string","enum":["Feature"]},"id":{"type":"string"},"links":links,
                "geometry":{"type":"object","required":["type","coordinates"],"properties":{
                    "type":{"type":"string","enum":["Point","LineString","Polygon","MultiLineString","MultiPolygon"]},
                    "coordinates":{"type":"array","items":{}}}},
                "properties":{"type":"object","properties":{
                    "layer":{"type":"string"},"class":{"type":"string"},"cell":{"type":"string"},
                    "edition":{"type":"integer"},"update":{"type":"integer"},"scale":{"type":"integer"},
                    "depth_m":{"type":"number"},"OBJNAM":{"type":"string"},"NOBJNM":{"type":"string"}
                },"additionalProperties":{"type":"string"}}
            }}
        }}
    })
}
