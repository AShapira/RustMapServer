"""Select, generalize and project the optional Overture Divisions overlay."""
import math
from collections import defaultdict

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
BORDER_FIELDS = ["id", "geometry", "subtype", "class", "is_disputed", "perspectives", "division_ids"]
AREA_FIELDS = ["id", "division_id", "geometry", "subtype", "is_land", "is_territorial"]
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
    territories = set()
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
            if row["subtype"] in CAPITAL_OF:
                territories.add(row["id"])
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
            for layer in ("cities", "countries")}, territories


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


def outer_limits(batches, territories, shared):
    """Retain only the open-water portions of each territorial outline."""
    land, water = {}, {}
    for batch in batches("division_area", AREA_FIELDS):
        keep = pc.is_in(batch["division_id"], value_set=pa.array(sorted(territories)))
        for row in batch.filter(keep).to_pylist():
            if row["subtype"] not in CAPITAL_OF or bool(row["is_land"]) == bool(row["is_territorial"]):
                continue
            target = land if row["is_land"] else water
            if row["division_id"] in target:
                raise ValueError(f"Duplicate division area for {row['division_id']}")
            target[row["division_id"]] = row

    # Overture cuts polygons at the antimeridian. The cut itself is not a limit.
    seam = sh.MultiLineString([[(x, -90), (x, 90)] for x in (-180, 180)])
    limits = []
    for key, area in sorted(water.items()):
        if key not in land:
            raise ValueError(f"Missing land area for territorial division {key}")
        extent = sh.from_wkb(area["geometry"])
        dry = sh.from_wkb(land[key]["geometry"])
        for geom in (extent, dry):
            if geom.geom_type not in ("Polygon", "MultiPolygon") or geom.is_empty or not geom.is_valid:
                raise ValueError(f"Invalid division area for {key}")
        rings = []
        for polygon in sh.get_parts(extent):
            # A pole-spanning world rectangle (Antarctica) is an administrative
            # envelope. Its parallel and projection cutoff are not sea limits.
            west, _, east, _ = polygon.bounds
            if east - west == 360 and polygon.area >= .999 * polygon.envelope.area:
                continue
            xy = sh.get_coordinates(polygon.exterior)
            # Some split edges (e.g. Fiji) deviate from 180° by one source
            # coordinate unit. Snap these before subtracting the seam.
            edge = np.abs(xy[:, 0]) >= 179.9999999
            xy[edge, 0] = np.copysign(180., xy[edge, 0])
            rings.extend(split_seam(sh.LineString(xy)))
        if not rings:
            continue
        outline = sh.MultiLineString(rings)
        # Remove the exact unsimplified edges before generalization. Include
        # hidden variants so a perspective cannot reintroduce them as dashes.
        if key in shared:
            outline = outline.difference(sh.MultiLineString(shared[key]))
        remaining = sh.line_merge(outline.difference(dry).difference(seam))
        if not remaining.is_empty:
            limits.append((area["id"], remaining))

    # Some adjacent areas share segments with no division_boundary record.
    # Assign these just once, deterministically, regardless of partition order.
    index = sh.STRtree([geom for _, geom in limits])
    for i, (source, geom) in enumerate(limits):
        for j in sorted(index.query(geom, predicate="intersects")):
            if j < i:
                geom = geom.difference(limits[j][1])
        yield source, sh.line_merge(geom), True, False, True


def boundaries(batches, perspective, territories):
    shared = defaultdict(list)
    for batch in batches("division_boundary", BORDER_FIELDS):
        for row in batch.filter(pc.equal(batch["subtype"], "country")).to_pylist():
            rule = row.get("perspectives")
            if row["class"] not in ("land", "maritime"):
                continue
            geom = sh.from_wkb(row["geometry"])
            if geom.geom_type not in ("LineString", "MultiLineString") or not geom.is_valid:
                raise ValueError(f"Invalid country boundary {row['id']}")
            parts = [part for line in lines(geom) for part in split_seam(line)]
            for key in row["division_ids"]:
                shared[key].extend(parts)
            if visible(rule, perspective):
                disputed = bool(row.get("is_disputed") or rule) and not (
                    rule and perspective and rule["mode"] == "accepted_by")
                yield row["id"], sh.MultiLineString(parts), row["class"] == "maritime", disputed, False
    yield from outer_limits(batches, territories, shared)


def borders(batches, levels, perspective, territories):
    result = {"borders_" + name: [] for name in levels}
    for source, geom, maritime, disputed, outer in boundaries(batches, perspective, territories):
        for part in lines(geom):
            west, _, east, _ = part.bounds
            for level, (_, tolerance) in levels.items():
                # Keep a bend in small arcs that leave and rejoin the date line.
                if outer and (west == -180 or east == 180) and east > west:
                    tolerance = min(tolerance, (east - west) / 2)
                simple = part.simplify(tolerance, preserve_topology=False) if tolerance else part
                # GEOS can reduce a closed enclave to two identical endpoints.
                if not simple.length:
                    continue
                # Bound the amount of linework a close-up R-tree hit must decode.
                xy = sh.get_coordinates(simple)
                for i in range(0, len(xy)-1, 512):
                    segment = sh.MultiLineString([xy[i:i+513]])
                    if not segment.length:
                        continue
                    result["borders_" + level].append(dict(
                        source_id=source, maritime=int(maritime), disputed=int(disputed),
                        outer_limit=int(outer), geom=segment.wkb))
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
        if "outer_limit" in table.column_names:
            stats["outer_limit_rows"] = int(pc.sum(table["outer_limit"]).as_py())
    return stats


def build(path, batches, args):
    rows, territories = places(batches, args.perspective)
    rows.update(borders(batches, args.levels, args.perspective, territories))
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
