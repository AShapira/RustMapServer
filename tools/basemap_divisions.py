"""Select, generalize and project the optional Overture Divisions overlay."""
import math

import numpy as np
import pyarrow as pa
import pyarrow.compute as pc
import pyogrio
import shapely as sh
from pyproj import Transformer

# Minimum zoom, minimum prominence OR population. All capitals enter by z5.
CITY_TIERS = ((2, 97, 8_000_000), (3, 93, 3_000_000), (4, 88, 1_000_000),
              (5, 85, 500_000), (6, 80, 250_000))
CAPITAL_OF = {"country", "dependency"}
WEB_LATITUDE = math.degrees(math.atan(math.sinh(math.pi)))
BORDER_FIELDS = ["id", "geometry", "subtype", "class", "is_disputed", "perspectives"]
PLACE_FIELDS = ["id", "geometry", "subtype", "class", "names.primary", "names.common",
                "wikidata", "population", "cartography.prominence", "capital_of_divisions",
                "country", "perspectives"]


def visible(rule, perspective):
    if not rule:
        return True
    specified = perspective in rule["countries"]
    if rule["mode"] == "accepted_by":
        return specified
    if rule["mode"] == "disputed_by":
        return not specified
    raise ValueError("Unknown Overture perspective mode")


def places(batches, perspective):
    """Filter columnar batches before materializing strings from millions of settlements."""
    chosen = {}
    codes = set()
    for batch in batches("division", PLACE_FIELDS):
        kind = batch["subtype"]
        keep = pc.or_kleene(pc.is_in(kind, value_set=pa.array(sorted(CAPITAL_OF))),
                            pc.and_kleene(pc.equal(kind, "locality"),
                                          pc.or_kleene(pc.equal(batch["class"], "city"),
                                                       pc.greater_equal(batch["population"], 1_000_000))))
        keep = pc.or_kleene(keep, pc.is_valid(batch["capital_of_divisions"]))
        for row in batch.filter(keep).to_pylist():
            if row["subtype"] in CAPITAL_OF:
                codes.add(row.get("country"))
            if not visible(row.get("perspectives"), perspective):
                continue
            names = row["names"] or {}
            name = (dict(names.get("common") or []).get("en") or names.get("primary") or "").strip()
            if not name:
                continue
            capital = any(c["subtype"] in CAPITAL_OF for c in row.get("capital_of_divisions") or [])
            pop = row.get("population") or 0
            rank = (row.get("cartography") or {}).get("prominence") or 0
            if row["subtype"] == "country":
                # Country features have no prominence in 2026-07. Defer long
                # labels and countries without population data at world scales.
                layer = "countries"
                zoom = 1 + sum(pop < threshold for threshold in (100_000_000, 25_000_000, 5_000_000))
                if len(name) > 18:
                    zoom = max(zoom, 4)
            else:
                # Some major localities (e.g. Lagos) have no class. Exclude boroughs,
                # villages and administrative districts with high population alone.
                if not capital and not (row["subtype"] == "locality" and (
                        row["class"] == "city" or
                        (row["class"] is None and pop >= 1_000_000 and rank >= 70))):
                    continue
                layer = "cities"
                zoom = next((z for z, p, n in CITY_TIERS
                             if rank >= p or pop >= n or (capital and z >= 5)), None)
                if zoom is None:
                    continue
            key = (layer, row.get("wikidata") or row["id"])
            priority = (not capital, zoom, -rank, -pop, row["id"])
            if key not in chosen or priority < chosen[key][0]:
                chosen[key] = (priority, dict(source_id=row["id"], name=name, population=pop,
                                              prominence=rank, capital=int(capital), min_zoom=zoom,
                                              geom=row["geometry"]))
    if perspective and perspective not in codes:
        raise ValueError(f"Unknown perspective {perspective} in this Overture release")
    return {layer: [record for (kind, _), (_, record) in sorted(chosen.items()) if kind == layer]
            for layer in ("cities", "countries")}


def lines(geom):
    if geom.geom_type == "LineString":
        if geom.length > 0:
            yield geom
    elif geom.geom_type in ("MultiLineString", "GeometryCollection"):
        for part in geom.geoms:
            yield from lines(part)


def split_seam(line):
    coords = sh.get_coordinates(line)
    if not np.any(np.abs(np.diff(coords[:, 0])) > 180):
        yield line
        return
    coords[:, 0] = np.unwrap(coords[:, 0], period=360)
    unwrapped = sh.LineString(coords)
    lo, _, hi, _ = unwrapped.bounds
    for k in range(math.floor((lo + 180) / 360), math.floor((hi + 180) / 360) + 1):
        part = unwrapped.intersection(sh.box(360*k - 180, -90, 360*k + 180, 90))
        yield from lines(sh.transform(part, lambda xy: xy - [360*k, 0]))


def borders(batches, levels, perspective):
    result = {"borders_" + name: [] for name in levels}
    for batch in batches("division_boundary", BORDER_FIELDS):
        for row in batch.filter(pc.equal(batch["subtype"], "country")).to_pylist():
            rule = row.get("perspectives")
            if row["class"] not in ("land", "maritime") or not visible(rule, perspective):
                continue
            disputed = bool(row.get("is_disputed") or rule) and not (
                rule and perspective and rule["mode"] == "accepted_by")
            geom = sh.from_wkb(row["geometry"])
            if geom.geom_type not in ("LineString", "MultiLineString") or not geom.is_valid:
                raise ValueError(f"Invalid country boundary {row['id']}")
            for line in lines(geom):
                for part in split_seam(line):
                    for level, (_, tolerance) in levels.items():
                        simple = part.simplify(tolerance, preserve_topology=False) if tolerance else part
                        # GEOS can reduce a closed enclave to two identical
                        # endpoints. It has no visible line at this level.
                        if not simple.length:
                            continue
                        # Bound the amount of linework a close-up R-tree hit must decode.
                        xy = sh.get_coordinates(simple)
                        for i in range(0, len(xy)-1, 512):
                            segment = sh.MultiLineString([xy[i:i+513]])
                            if not segment.length:
                                continue
                            result["borders_" + level].append(dict(
                                source_id=row["id"], maritime=int(row["class"] == "maritime"),
                                disputed=int(disputed), geom=segment.wkb))
    return result


def geometry_type(layer):
    if layer.startswith("borders_"):
        return "MultiLineString"
    if layer in ("cities", "countries"):
        return "Point"
    return "MultiPolygon"


def write(path, layer, table, source_crs, crs):
    """Repacking uses the same projection and polar cut as an original build."""
    shapes = sh.from_wkb(table["geom"].to_numpy(zero_copy_only=False))
    if source_crs != crs:
        if crs == "EPSG:3857":
            bounds = sh.bounds(shapes)
            window = sh.box(-180, -WEB_LATITUDE, 180, WEB_LATITUDE)
            for i in np.flatnonzero((bounds[:, 1] < -WEB_LATITUDE) | (bounds[:, 3] > WEB_LATITUDE)):
                cut = shapes[i].intersection(window)
                shapes[i] = sh.MultiLineString(list(lines(cut))) if layer.startswith("borders_") else cut
        project = Transformer.from_crs(source_crs, crs, always_xy=True)
        shapes = sh.transform(shapes, project.transform, interleaved=False)
        keep = sh.length(shapes) > 0 if layer.startswith("borders_") else ~sh.is_empty(shapes)
        shapes = shapes[keep]
        table = table.filter(keep)
        table = table.set_column(table.schema.get_field_index("geom"), "geom",
                                 pa.array(sh.to_wkb(shapes), type=pa.binary()))
    if not len(shapes):
        raise ValueError(f"No {layer} in the selected projection and perspective")
    if not sh.is_valid(shapes).all() or sh.is_empty(shapes).any():
        raise ValueError(f"Invalid projected geometry in {layer}")
    pyogrio.write_arrow(table, path, layer=layer, driver="GPKG", geometry_type=geometry_type(layer),
                        geometry_name="geom", crs=crs,
                        layer_options={"SPATIAL_INDEX": "YES", "GEOMETRY_NAME": "geom"})
    stats = {"rows": len(table), "vertices": int(sh.get_num_coordinates(shapes).sum())}
    if layer.startswith("borders_"):
        stats.update(maritime_rows=int(pc.sum(table["maritime"]).as_py()),
                     disputed_rows=int(pc.sum(table["disputed"]).as_py()))
    return stats


def build(path, batches, args):
    rows = places(batches, args.perspective)
    rows.update(borders(batches, args.levels, args.perspective))
    stats = {}
    for layer, records in rows.items():
        if not records:
            raise ValueError(f"No records for {layer}")
        stats[layer] = write(path, layer, pa.Table.from_pylist(records), "EPSG:4326", args.crs)
    return stats


def copy(source, path, levels, crs):
    result = {}
    for layer in ["cities", "countries", *("borders_" + name for name in levels)]:
        meta, table = pyogrio.read_arrow(source, layer=layer)
        result[layer] = write(path, layer, table, meta["crs"], crs)
    return result
