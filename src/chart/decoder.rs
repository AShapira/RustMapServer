//! All GDAL handles and virtual exchange files have a shorter lifetime than the input buffers.
use super::{cell_id, coverage_bounds, Cell, CellMeta, Feature, Geometry, Polygon};
use gdal::vector::{FieldValue, Geometry as OgrGeometry, LayerAccess};
use gdal::{Dataset, DatasetOptions, GdalOpenFlags};
use std::collections::BTreeMap;
use std::ffi::{c_char, CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_IMPORT: AtomicU64 = AtomicU64::new(0);
thread_local! {
    static IMPORT_ERROR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// GDAL can warn and continue with a partially applied update. Its Rust iterator also
/// returns None for both EOF and read errors. Capture both on the calling thread.
unsafe extern "C" fn capture_error(level: gdal_sys::CPLErr::Type, _: i32, msg: *const c_char) {
    let broken = level >= gdal_sys::CPLErr::CE_Failure
        || (level == gdal_sys::CPLErr::CE_Warning && !msg.is_null() && {
            // CPL guarantees a null-terminated message for the duration of this callback.
            let message = unsafe { CStr::from_ptr(msg) }.to_string_lossy();
            message.contains("RCNM=")
                || message.contains("RVER")
                || message.contains("update failed")
        });
    if broken {
        IMPORT_ERROR.with(|v| v.set(true));
    }
}

struct ImportScope(CString);
impl ImportScope {
    fn new() -> Result<Self, String> {
        let number = NEXT_IMPORT.fetch_add(1, Ordering::Relaxed);
        let dir = CString::new(format!("/vsimem/enc-import-{number}")).unwrap();
        // GDAL's VSI directory and error handler stack are private to the process.
        // Each invocation has a unique path even when catalogues reload concurrently.
        unsafe {
            if gdal_sys::VSIMkdir(dir.as_ptr(), 0o700) != 0 {
                return Err("Unable to reserve GDAL memory namespace".into());
            }
            gdal_sys::CPLErrorReset();
            gdal_sys::CPLPushErrorHandler(Some(capture_error));
        }
        IMPORT_ERROR.with(|v| v.set(false));
        Ok(Self(dir))
    }
}
impl Drop for ImportScope {
    fn drop(&mut self) {
        unsafe {
            gdal_sys::CPLPopErrorHandler();
            gdal_sys::VSIRmdir(self.0.as_ptr());
        }
    }
}

struct Header {
    edition: u32,
    update: u32,
    usage: u32,
    name: String,
    scale: Option<u32>,
    depth_unit: Option<u32>,
}

fn dataset(path: &Path, apply: bool) -> Result<Dataset, String> {
    let options = [
        if apply {
            "UPDATES=APPLY"
        } else {
            "UPDATES=IGNORE"
        },
        "SPLIT_MULTIPOINT=ON",
        "ADD_SOUNDG_DEPTH=ON",
        "LNAM_REFS=ON",
        "LIST_AS_STRING=ON",
        "RETURN_LINKAGES=ON",
        "RETURN_PRIMITIVES=ON",
    ];
    Dataset::open_ex(
        path,
        DatasetOptions {
            open_flags: GdalOpenFlags::GDAL_OF_VECTOR,
            allowed_drivers: Some(&["S57"]),
            open_options: Some(&options),
            ..Default::default()
        },
    )
    .map_err(|_| "Unreadable or protected S-57 exchange member".into())
}

fn header(ds: &Dataset) -> Result<Header, String> {
    let mut layer = ds.layer_by_name("DSID").map_err(|_| "Missing S-57 DSID")?;
    let f = layer.features().next().ok_or("Missing S-57 DSID record")?;
    let field = |name: &str| -> Option<String> {
        f.field_as_string(f.field_index(name).ok()?).ok().flatten()
    };
    let numeric = |name: &str| field(name).and_then(|s| s.trim().parse::<u32>().ok());
    Ok(Header {
        edition: numeric("DSID_EDTN").ok_or("Invalid S-57 edition")?,
        update: numeric("DSID_UPDN").ok_or("Invalid S-57 update")?,
        usage: numeric("DSID_INTU").ok_or("Invalid S-57 intended usage")?,
        name: field("DSID_DSNM").ok_or("Missing S-57 dataset name")?,
        scale: numeric("DSPM_CSCL"),
        depth_unit: numeric("DSPM_DUNI"),
    })
}

/// Consume a base (member 0), followed by numbered updates. The caller owns the
/// raw buffers and, for S-63, clears them on return (including error returns).
pub fn decode_exchange(id: &str, parts: &mut [(u32, Vec<u8>)]) -> Result<Cell, String> {
    read_exchange(id, parts, true)?.ok_or_else(|| format!("Cell {id} is cancelled"))
}

pub(super) fn read_exchange(
    id: &str,
    parts: &mut [(u32, Vec<u8>)],
    features: bool,
) -> Result<Option<Cell>, String> {
    with_exchange(id, parts, |ds, h, has_increment| {
        read_cell(id, ds, h, has_increment, features)
    })
}

/// Decode only the preceding state. The caller has already verified the complete
/// exchange against the same source as the current features.
pub(super) fn review(cell: &Cell, parts: &mut [(u32, Vec<u8>)]) -> Result<Vec<Feature>, String> {
    let meta = &cell.meta;
    let Some(((number, _), earlier)) = parts.split_last_mut() else {
        return Err("Missing exchange for review".into());
    };
    if *number != meta.update {
        return Err("Mismatched last update for review".into());
    }
    with_exchange(&meta.id, earlier, |ds, h, _| {
        if h.edition != meta.edition || h.update + 1 != meta.update {
            return Err("Incomplete update for review".into());
        }
        let before = read_features(ds)?;
        Ok(changes(&before, &cell.features))
    })?
    .ok_or_else(|| "Cancelled cell before last update".into())
}

fn with_exchange<T>(
    id: &str,
    parts: &mut [(u32, Vec<u8>)],
    read: impl FnOnce(&Dataset, Header, bool) -> Result<T, String>,
) -> Result<Option<T>, String> {
    if !cell_id(id) || parts.first().map(|p| p.0) != Some(0) {
        return Err(format!("Missing or invalid base for {id}"));
    }
    if parts.windows(2).any(|p| p[1].0 <= p[0].0 || p[1].0 > 999) {
        return Err(format!("Invalid member ordering for {id}"));
    }
    let scope = ImportScope::new()?;
    let dir = Path::new(scope.0.to_str().unwrap());
    // The unique basename also prevents GDAL from finding unrelated updates in
    // alternative numbered directories it probes while reading exchange sets.
    let stem = format!("{}_{}", dir.file_name().unwrap().to_string_lossy(), id);
    let base_path = dir.join(format!("{stem}.000"));
    let (base, updates) = parts.split_first_mut().unwrap();
    let mut guards = vec![gdal::vsi::create_mem_file_from_ref(&base_path, &mut base.1)
        .map_err(|_| "Cannot register base in GDAL memory")?];
    let base_header = header(&dataset(&base_path, false)?)?;
    if !base_header.name.eq_ignore_ascii_case(&format!("{id}.000")) || base_header.update > 999 {
        return Err(format!("Incorrect DSID for {id}.000"));
    }
    if base_header.edition == 0 {
        return Ok(None);
    }
    let (mut expected, mut edition) = (base_header.update, base_header.edition);
    for (number, bytes) in updates {
        let original_name = format!("{id}.{number:03}");
        // GDAL enumerates siblings from .001 even for reissued bases. Give
        // pending updates consecutive virtual slots and validate each original
        // DSID (including its actual update number) before permitting the import.
        let pending = *number > base_header.update;
        let virtual_name = if pending {
            format!("{stem}.{:03}", *number - base_header.update)
        } else {
            format!("included-{original_name}")
        };
        let path = dir.join(virtual_name);
        let guard = gdal::vsi::create_mem_file_from_ref(&path, bytes)
            .map_err(|_| "Cannot register update in GDAL memory")?;
        let h = header(&dataset(&path, false)?)?;
        if !h.name.eq_ignore_ascii_case(&original_name)
            || h.update != *number
            || (h.edition != base_header.edition && h.edition != 0)
        {
            return Err(format!("Mismatched update DSID in {original_name}"));
        }
        if !pending {
            continue;
        }
        if *number != expected + 1 || edition == 0 {
            return Err(format!("Incomplete or cancelled update chain for {id}"));
        }
        expected = *number;
        edition = h.edition;
        guards.push(guard);
    }
    let ds = dataset(&base_path, true)?;
    let h = header(&ds)?;
    if h.update != expected
        || h.edition != edition
        || !h.name.eq_ignore_ascii_case(&base_header.name)
    {
        return Err(format!(
            "GDAL did not apply the expected edition {edition} update {expected} of {id}"
        ));
    }
    if IMPORT_ERROR.with(|v| v.get()) {
        return Err(format!("Invalid chart records in {id}"));
    }
    if edition == 0 {
        return Ok(None);
    }
    let value = read(&ds, h, expected > base_header.update)?;
    if IMPORT_ERROR.with(|v| v.get()) {
        return Err(format!("GDAL failed to read chart records in {id}"));
    }
    Ok(Some(value))
}

fn read_cell(
    id: &str,
    ds: &Dataset,
    h: Header,
    has_increment: bool,
    features: bool,
) -> Result<Cell, String> {
    if h.depth_unit != Some(1) {
        return Err(format!("Unsupported depth units in {id}"));
    }
    let scale = h
        .scale
        .filter(|s| *s > 0)
        .ok_or_else(|| format!("Missing compilation scale in {id}"))?;
    let (coverage, exclusions) = read_masks(ds)?;
    // GDAL lists the classes present in the updated exchange. Skip DSID,
    // topology primitives, meta objects and non-spatial collections.
    let mut classes: Vec<_> = ds
        .layers()
        .filter_map(|l| super::ObjectClass::parse(l.name().as_bytes()))
        .collect();
    classes.sort_unstable();
    classes.dedup();
    let bbox =
        coverage_bounds(&coverage).ok_or_else(|| format!("No positive coverage for {id}"))?;
    let features = if features { read_features(ds)? } else { vec![] };
    let usage = if id.as_bytes()[2].eq_ignore_ascii_case(&b'B') || h.usage == 10 {
        99
    } else {
        h.usage
    };
    Ok(Cell {
        meta: CellMeta {
            id: id.to_string(),
            edition: h.edition,
            update: h.update,
            has_increment,
            scale,
            usage,
            bbox,
            coverage,
            exclusions,
            classes,
        },
        corrections: Default::default(),
        features,
    })
}

fn read_masks(ds: &Dataset) -> Result<(Vec<Polygon>, Vec<Polygon>), String> {
    let mut masks = ds
        .layer_by_name("M_COVR")
        .map_err(|_| "Missing M_COVR coverage")?;
    let mut coverage = vec![];
    let mut exclusions = vec![];
    for f in masks.features() {
        let cat = f
            .field_index("CATCOV")
            .and_then(|i| f.field_as_integer(i))
            .map_err(|e| e.to_string())?;
        let target = match cat {
            Some(1) => &mut coverage,
            Some(2) => &mut exclusions,
            _ => continue,
        };
        if let Some(geom) = f.geometry() {
            flatten(geom, &mut |part| {
                if let Geometry::Polygon(poly) = part {
                    target.push(poly);
                }
            })?;
        }
    }
    Ok((coverage, exclusions))
}

fn xy(geom: &OgrGeometry) -> Result<Vec<[f64; 2]>, String> {
    (0..geom.point_count())
        .map(|i| {
            let (x, y, _) = geom.get_point(i as i32);
            if !(x.is_finite() && y.is_finite()) {
                return Err("Invalid coordinate in ENC geometry".into());
            }
            Ok([x, y])
        })
        .collect()
}

pub(crate) fn flatten(geom: &OgrGeometry, emit: &mut impl FnMut(Geometry)) -> Result<(), String> {
    if geom.is_empty() {
        return Ok(());
    }
    match geom.geometry_name().as_str() {
        "POINT" => {
            let (x, y, z) = geom.get_point(0);
            if ![x, y, z].into_iter().all(f64::is_finite) {
                return Err("Invalid point in ENC geometry".into());
            }
            emit(Geometry::Point([x, y, z]));
        }
        "LINESTRING" | "LINEARRING" => emit(Geometry::Line(xy(geom)?)),
        "POLYGON" => {
            let mut polygon = Vec::with_capacity(geom.geometry_count());
            for i in 0..geom.geometry_count() {
                let ring = xy(&geom.get_geometry(i))?;
                // Known ENC producers occasionally include empty interior rings.
                if ring.len() >= 4 {
                    polygon.push(ring);
                } else if i == 0 {
                    return Ok(());
                }
            }
            if !polygon.is_empty() {
                emit(Geometry::Polygon(polygon));
            }
        }
        "MULTIPOINT" | "MULTILINESTRING" | "MULTIPOLYGON" | "GEOMETRYCOLLECTION" => {
            for i in 0..geom.geometry_count() {
                flatten(&geom.get_geometry(i), emit)?;
            }
        }
        name => return Err(format!("Unsupported ENC geometry {name}")),
    }
    Ok(())
}

fn text(value: FieldValue) -> String {
    use FieldValue::*;
    fn list<T: ToString>(values: Vec<T>) -> String {
        values
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",")
    }
    match value {
        StringValue(s) => s,
        IntegerValue(n) => n.to_string(),
        Integer64Value(n) => n.to_string(),
        RealValue(n) => n.to_string(),
        IntegerListValue(v) => list(v),
        Integer64ListValue(v) => list(v),
        RealListValue(v) => list(v),
        StringListValue(v) => v.join(","),
        DateValue(d) => d.to_string(),
        DateTimeValue(d) => d.to_string(),
    }
}

fn read_features(ds: &Dataset) -> Result<Vec<Feature>, String> {
    let mut out = Vec::new();
    for mut layer in ds.layers() {
        let class = layer.name();
        if matches!(class.as_str(), "DSID" | "M_COVR") {
            continue;
        }
        let fields: Vec<_> = layer
            .defn()
            .fields()
            .map(|f| (f.name(), f.field_type()))
            .collect();
        for f in layer.features() {
            // Non-spatial association records can occur in populated layers.
            let geom = if unsafe { gdal_sys::OGR_F_GetGeometryRef(f.c_feature()).is_null() } {
                None
            } else {
                f.geometry()
            };
            if geom.is_none() && class != "Edge" {
                continue;
            }
            let mut attributes = BTreeMap::new();
            for (i, (key, kind)) in fields.iter().enumerate() {
                // GeoRust 0.19.0 treats an unset integer array as a Rust slice
                // from a null GDAL pointer. Empty set arrays also have null data.
                let present = unsafe {
                    let raw = f.c_feature();
                    let index = i as i32;
                    if gdal_sys::OGR_F_IsFieldSetAndNotNull(raw, index) == 0 {
                        false
                    } else {
                        let mut count = 0;
                        match *kind {
                            gdal_sys::OGRFieldType::OFTIntegerList => {
                                !gdal_sys::OGR_F_GetFieldAsIntegerList(raw, index, &mut count)
                                    .is_null()
                                    && count > 0
                            }
                            gdal_sys::OGRFieldType::OFTInteger64List => {
                                !gdal_sys::OGR_F_GetFieldAsInteger64List(raw, index, &mut count)
                                    .is_null()
                                    && count > 0
                            }
                            gdal_sys::OGRFieldType::OFTRealList => {
                                !gdal_sys::OGR_F_GetFieldAsDoubleList(raw, index, &mut count)
                                    .is_null()
                                    && count > 0
                            }
                            _ => true,
                        }
                    }
                };
                if present {
                    if let Some(value) = f.field(i).map_err(|e| e.to_string())? {
                        attributes.insert(key.clone(), text(value));
                    }
                }
            }
            if class == "Edge" {
                // OGR's Edge geometry omits the start and end nodes, including
                // for valid straight edges with zero intermediate vertices.
                let middle = geom.map(xy).transpose()?.unwrap_or_default();
                out.push(Feature {
                    class: class.clone(),
                    attributes,
                    geometry: Geometry::Line(middle),
                });
            } else if let Some(geom) = geom {
                flatten(geom, &mut |geometry| {
                    out.push(Feature {
                        class: class.clone(),
                        attributes: attributes.clone(),
                        geometry,
                    })
                })?;
            }
        }
    }
    complete_edges(&mut out);
    Ok(out)
}

fn complete_edges(features: &mut Vec<Feature>) {
    use std::collections::HashMap;
    let nodes: HashMap<u32, [f64; 2]> = features
        .iter()
        .filter(|f| f.class == "ConnectedNode")
        .filter_map(|f| {
            let Geometry::Point([x, y, _]) = f.geometry else {
                return None;
            };
            Some((f.attributes.get("RCID")?.parse().ok()?, [x, y]))
        })
        .collect();
    features.retain_mut(|f| {
        if f.class != "Edge" {
            return true;
        }
        let node = |field| -> Option<[f64; 2]> {
            nodes
                .get(&f.attributes.get(field)?.parse::<u32>().ok()?)
                .copied()
        };
        let (Some(start), Some(end)) = (node("NAME_RCID_0"), node("NAME_RCID_1")) else {
            // Omit the unavailable edge. Original class geometry still allows a
            // feature with incomplete native edge references to be portrayed.
            return false;
        };
        let Geometry::Line(points) = &mut f.geometry else {
            return false;
        };
        points.reserve(2);
        points.insert(0, start);
        points.push(end);
        true
    });
}

// Compare complete multipart records, including geometry changes from updated edges.
fn changes(before: &[Feature], after: &[Feature]) -> Vec<Feature> {
    fn records(fs: &[Feature]) -> BTreeMap<(&str, &str), Vec<&Feature>> {
        let mut result = BTreeMap::new();
        for f in fs {
            if f.class.len() != 6 || f.class.starts_with("M_") {
                continue;
            }
            if let Some(id) = f.attributes.get("RCID") {
                result
                    .entry((f.class.as_str(), id.as_str()))
                    .or_insert_with(Vec::new)
                    .push(f);
            }
        }
        result
    }
    let mut previous = records(before);
    let mut out = vec![];
    let mut mark = |f: &Feature, kind: &str| {
        out.push(Feature {
            class: f.class.clone(),
            geometry: f.geometry.clone(),
            attributes: BTreeMap::from([("change".into(), kind.into())]),
        })
    };
    for (key, current) in records(after) {
        let kind = match previous.remove(&key) {
            None => "added",
            Some(old) if old == current => continue,
            Some(_) => "modified",
        };
        for f in current {
            mark(f, kind)
        }
    }
    for f in previous.into_values().flatten() {
        mark(f, "deleted")
    }
    out
}

#[test]
fn review_tracks_changed_multipart_records_and_only_retains_change_metadata() {
    let part = |id: &str, x: f64| Feature {
        class: "SOUNDG".into(),
        geometry: Geometry::Point([x, 0., 1.]),
        attributes: BTreeMap::from([("RCID".into(), id.into()), ("INFORM".into(), "note".into())]),
    };
    let before = [part("1", 1.), part("1", 2.), part("2", 3.), part("3", 4.)];
    let after = [part("1", 1.), part("1", 2.1), part("2", 3.), part("4", 5.)];
    let marks = changes(&before, &after);
    assert_eq!(marks.len(), 4);
    assert_eq!(marks[3].geometry, before[3].geometry);
    for (f, kind) in marks
        .iter()
        .zip(["modified", "modified", "added", "deleted"])
    {
        assert_eq!(
            f.attributes,
            BTreeMap::from([("change".into(), kind.into())])
        );
    }
}
