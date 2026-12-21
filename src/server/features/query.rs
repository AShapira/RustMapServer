//! OGC API Features Core query parameters and the literal nameContains extension.
use super::Failure;
use crate::chart::Feature;
use chrono::DateTime;
use std::collections::BTreeMap;

pub(super) const DEFAULT: usize = 25;
pub(super) const MAX: usize = 1000;

#[derive(Debug)]
pub(super) struct Query {
    pub bbox: Option<[f64; 4]>,
    pub limit: usize,
    pub name: String,
    pub cursor: Option<(String, usize)>,
    pub parameters: BTreeMap<String, String>,
}

fn bbox(raw: &str) -> Result<[f64; 4], Failure> {
    let err = Failure::Invalid("bbox");
    let values = raw
        .split(',')
        .map(|v| v.trim().parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| err)?;
    if !values.iter().all(|n| n.is_finite()) {
        return Err(err);
    }
    // All S-57 positions are 2D. Sounding depth is not ellipsoidal height.
    let (w, s, e, n) = match values.as_slice() {
        [w, s, e, n] => (*w, *s, *e, *n),
        [w, s, z, e, n, h] if z <= h => (*w, *s, *e, *n),
        _ => return Err(err),
    };
    if w.abs() > 180. || e.abs() > 180. || s < -90. || n > 90. || s > n {
        return Err(err);
    }
    Ok([w, s, e, n])
}

// ENC source dates and update numbers do not define temporal geometry. Core
// still requires validation of the parameter and matching all undated features.
fn datetime(raw: &str) -> Result<(), Failure> {
    let err = Failure::Invalid("datetime");
    let timestamp = |s: &str| DateTime::parse_from_rfc3339(s).map_err(|_| err);
    if let Some((a, b)) = raw.split_once('/') {
        let endpoint = |s: &str| {
            if matches!(s, "" | "..") {
                Ok(None)
            } else {
                timestamp(s).map(Some)
            }
        };
        match (endpoint(a)?, endpoint(b)?) {
            (None, None) => return Err(err),
            (Some(a), Some(b)) if a > b => return Err(err),
            _ => {}
        }
    } else {
        timestamp(raw)?;
    }
    Ok(())
}

impl Query {
    pub fn parse(raw: Option<&str>, items: bool) -> Result<Self, Failure> {
        let mut parameters = BTreeMap::new();
        for (k, v) in form_urlencoded::parse(raw.unwrap_or_default().as_bytes()) {
            match k.as_ref() {
                "f" if matches!(v.as_ref(), "json" | "geojson") => {}
                "limit" | "bbox" | "cursor" | "datetime" | "nameContains" if items => {}
                _ => return Err(Failure::Invalid("query parameter")),
            }
            if parameters.insert(k.into_owned(), v.into_owned()).is_some() {
                return Err(Failure::Invalid("duplicate parameter"));
            }
        }
        if let Some(s) = parameters.get("datetime") {
            datetime(s)?;
        }
        let limit = match parameters.get("limit") {
            Some(s) => s
                .parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or(Failure::Invalid("limit"))?
                .min(MAX),
            None => DEFAULT,
        };
        let cursor = if let Some(s) = parameters.get("cursor") {
            let err = Failure::Invalid("cursor");
            let (id, pos) = s.split_once('.').ok_or(err)?;
            Some((id.to_owned(), pos.parse::<usize>().map_err(|_| err)?))
        } else {
            None
        };
        Ok(Self {
            bbox: parameters.get("bbox").map(|s| bbox(s)).transpose()?,
            name: parameters
                .get("nameContains")
                .map(|s| s.trim().to_lowercase())
                .unwrap_or_default(),
            limit,
            cursor,
            parameters,
        })
    }

    pub fn matches(&self, f: &Feature) -> bool {
        (self.name.is_empty()
            || ["OBJNAM", "NOBJNM"].iter().any(|key| {
                f.attributes
                    .get(*key)
                    .is_some_and(|name| name.to_lowercase().contains(&self.name))
            }))
            && self
                .bbox
                .is_none_or(|bounds| super::geometry::intersects(&f.geometry, bounds))
    }

    pub fn href(&self, url: &str, next: Option<String>) -> String {
        let mut parameters = self.parameters.clone();
        if let Some(cursor) = next {
            parameters.insert("cursor".into(), cursor);
        }
        if parameters.is_empty() {
            return url.to_owned();
        }
        let encoded = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(parameters)
            .finish();
        format!("{url}?{encoded}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::Geometry;
    #[test]
    fn filters_are_literal_case_insensitive_and_optional() {
        let mut feature = Feature {
            class: "BOYLAT".into(),
            attributes: BTreeMap::new(),
            geometry: Geometry::Point([1., 2., 0.]),
        };
        let q = Query::parse(Some("nameContains=%20%C3%B8%25_%27%20"), true).unwrap();
        assert!(!q.matches(&feature));
        assert!(Query::parse(None, true).unwrap().matches(&feature));
        for key in ["OBJNAM", "NOBJNM"] {
            feature.attributes = BTreeMap::from([(key.into(), "NØ%_'123".into())]);
            assert!(q.matches(&feature));
            feature.attributes.clear();
        }
    }

    #[test]
    fn core_parameters() {
        let p = |s| Query::parse(Some(s), true);
        assert_eq!(p("bbox=170,0,-1,-170,3,10&limit=2000").unwrap().limit, MAX);
        assert!(p("datetime=../2020-05-04T03:00:00Z").is_ok());
        for invalid in [
            "bbox=0,1,2",
            "bbox=0,1,0,0",
            "bbox=NaN,2,3,4",
            "filter=x",
            "limit=0",
            "limit=1&limit=2",
            "datetime=2020-01-01",
            "datetime=2024-01-01T00:00:00Z/2020-01-01T00:00:00Z",
        ] {
            assert!(p(invalid).is_err(), "{invalid}");
        }
    }
}
