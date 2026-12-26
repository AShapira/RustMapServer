# ENC presentation API

These settings control onshore chart display. Safety contour and safety depth are visual thresholds only. The same settings apply to WMS 1.1.1 and 1.3.0 `GetMap`, WMTS 1.0.0 `GetTile` and each service's `GetFeatureInfo`. These `ENC_` query parameters and the discovery resource are RustMapServer extensions. Existing layer access checks and protected test-data notices apply to every style.

## Discover the available choices

`GET /presentation` returns JSON for this server. Use the same credentials as for the chart service. The endpoint contains no chart records or per-user selections. The service supplies the following version 1 fields.

| Field | Contents |
| --- | --- |
| `version` | Discovery schema version, currently `1` |
| `default_profile` | ID used when the request does not choose a profile |
| `profiles` | Map from ID to the complete settings object, including the built-in `standard` |
| `fields` | Array of `key`, `section`, `label` and `type`. A type is a list of possible values or one of `boolean`, `depth`, `date` or `list` |
| `groups` | Arrays of group ID, display name and usual visibility in Standard |
| `text_groups` | Arrays of text group ID and display name |
| `classes` | Chart class codes mapped to a representative `group`, a `locked` flag for all-Base classes and a `mixed` flag for varying rules |
| `colors` | Four water colours in shallow-to-deep order per palette. Two shades use the first and last entries |

The class list describes the bundled portrayal tables. A given layer can contain a subset. File-mode viewers use `GET /metadata` for human-readable names. `GetCapabilities` advertises the three palette styles and all named profiles for each accessible layer.

## Control the offline basemap

Check `layer.overview` in `GET /cells/{id}` or the corresponding layer in `GET /layers`. When present, use `ENC_OVERVIEW=true` to request the [offline basemap and chart boxes](basemap.md). When `overview.divisions` is true, the following independent switches default to true with the basemap enabled.

| Parameter | Content |
| --- | --- |
| `ENC_OVERVIEW_LAND_BORDERS` | Country borders on land |
| `ENC_OVERVIEW_MARITIME_BORDERS` | Shared maritime borders at all zooms and outer territorial limits from zoom 5 |
| `ENC_OVERVIEW_COUNTRY_NAMES` | Country names at overview scales |
| `ENC_OVERVIEW_CITIES` | Major cities and capitals, including their markers |

For example, append `&ENC_OVERVIEW=true&ENC_OVERVIEW_MARITIME_BORDERS=false` to a WMS GetMap or WMTS GetTile request for charts. Send the same options for chart GetFeatureInfo. Boolean values accept `true`, `false`, `1` and `0`. An explicit switch requires a package with Divisions and either the independent basemap in the layer list or `ENC_OVERVIEW=true`. Otherwise the service returns an invalid parameter error. The switches are independent of chart profiles.

## Configure the server

Add this optional top-level section to the YAML file. In Helm put it under `config.presentation`. Restart after changing the configuration.

```yaml
presentation:
  default_profile: standard
  profiles:
    harbor:
      depth_shades: 4
      shallow_contour: 2
      safety_contour: 8
      safety_depth: 7
      deep_contour: 20
      show_groups: [soundings, depth_contours]
      text: important
    survey:
      display: all
      depth_units: feet
      quality: true
      text: custom
      text_groups: [names, aids, lights]
```

- Omitting `presentation` starts the viewer, WMS and WMTS in `standard`. Command-line chart sources use this same profile and accept the request parameters below.
- `presentation.defaults` is an optional settings object overlaid on the built-in defaults. If it changes any values it creates the `server` profile and makes that the default unless `default_profile` is explicit. Each configured profile inherits these values. The `standard` profile always retains the built-in settings.
- `presentation.profiles` is a map of profile IDs to partial settings. Each list replaces the corresponding inherited list. Use `[]` to clear it. Named profiles have no further inheritance.
- `presentation.default_profile` must resolve to an available ID. To start all clients in the example harbour view, set it to `harbor`.
- IDs are case-sensitive, with 1–48 ASCII letters, digits, hyphens or underscores. Reserved IDs are `standard`, `server`, `custom`, `default`, `day`, `dusk` and `night`.
- Profiles are publicly discoverable to authorized clients. Use descriptive names and keep sensitive information out of them.

## Request precedence

1. Select the palette with WMS `STYLES` or WMTS `STYLE`. Use `day`, `dusk` or `night`. An empty style or `default` uses day. WMTS requires the `STYLE` key.
2. Select a profile with `ENC_PROFILE`, or use the server default. A named profile can instead occupy the style slot, using the day palette. A profile in the style slot and an explicit `ENC_PROFILE` together are invalid.
3. Override individual fields with `ENC_` followed by the uppercase YAML key. Parameter names are case-insensitive. Values use the spellings below. A WMS list of layers takes one style entry per layer or an empty `STYLES`. Query overrides apply to every requested layer.
4. Validate the complete result and resolve an empty viewing date to the current UTC date. For a tiled view, send the same explicit date on every tile and pick to avoid a change at midnight.

Use `true` or `false` in YAML. HTTP also accepts `1` or `0`. Lists in requests are comma-separated, trimmed, sorted and deduplicated. Supply an empty value to clear a list or date. A class or group cannot occur in both the show and hide lists. Dates use `YYYY-MM-DD`. All four numeric thresholds are **metres**, even when labels use feet or fathoms. Each must be finite and between 0 and 40,000 inclusive.

Invalid YAML settings prevent startup. Invalid map options, unknown `ENC_` keys, unknown group IDs or classes, conflicting profile selectors and duplicate parameter names return HTTP 400 with an OGC error. Check the response status before decoding an image.

## All settings

These are the built-in `standard` values. A different server default is visible in `/presentation`.

| YAML key | Standard | Choices and effect |
| --- | --- | --- |
| `display` | `standard` | `standard` or `all`. Base objects stay protected in both |
| `show_groups`, `hide_groups` | `[]` | Override object visibility by group ID |
| `show_classes`, `hide_classes` | `[]` | Override group decisions by class code, for example `BOYLAT` or `SOUNDG` |
| `depth_units` | `metres` | `metres`, `feet` or `fathoms`. One foot is 0.3048 m and one fathom is 1.8288 m |
| `safety_contour` | `30` | Requested water colour cutoff and contour line. Highlight the next deeper line if needed |
| `safety_depth` | `30` | Emphasize displayed sounding values less than or equal to this threshold |
| `water_coloring` | `consistent` | Use the requested cutoff in every cell. `per_cell` uses each cell’s selected contour or the request if none qualifies. The shallow pattern follows the colours |
| `depth_shades` | `2` | `2` or `4`. Four requires shallow ≤ requested safety contour ≤ deep |
| `shallow_contour` | `2` | First cutoff for four shades |
| `deep_contour` | `30` | Last cutoff for four shades |
| `shallow_pattern` | `false` | Pattern over shallow water |
| `contour_labels` | `none` | `none`, `safety` or `all` on visible contours |
| `shallow_dangers` | `false` | Extend isolated-danger symbols to eligible shallow water |
| `text` | `none` | `none`, `important`, `all` or `custom` |
| `text_groups` | `[]` | Label IDs used in `custom` mode |
| `national_names` | `false` | Prefer `NOBJNM` for object name labels when available |
| `point_symbols` | `simplified` | `simplified` or `paper` |
| `boundaries` | `plain` | `plain` or `symbolized` area boundaries |
| `full_sectors` | `false` | Extend sector legs to nominal light range where present |
| `unknown_objects` | `false` | Try the fallback lookup for unknown six-character classes |
| `scamin` | `true` | Apply each optional object's minimum display scale |
| `quality` | `false` | Show `M_QUAL` survey confidence patterns |
| `low_accuracy` | `true` | Mark low positional accuracy using chart quality attributes |
| `coverage` | `false` | Outline cell coverage and exclusions |
| `overscale` | `false` | Pattern where the view enlarges the cell beyond compilation scale |
| `highlight_info` | `false` | Mark objects with `INFORM` or `NINFOM` |
| `highlight_documents` | `false` | Mark `TXTDSC`, `NTXTDS` or `PICREP` references |
| `date` | `null` | First viewing day, defaulting to today in UTC |
| `end_date` | `null` | Inclusive last day. Requires an explicit first date no later than this value |
| `highlight_dates` | `false` | Mark visible objects with date attributes |
| `update_review` | `false` | Overlay the last applied incremental correction when a previous state exists |

### Group IDs

| Selection | IDs |
| --- | --- |
| Standard object groups | `drying`, `aids`, `lights`, `boundaries`, `restrictions`, `scale`, `cautions`, `routes`, `sea_lanes`, `standard_other` |
| Additional object groups | `soundings`, `cables`, `dangers`, `magnetic`, `depth_contours`, `seabed`, `tidal`, `other` |
| Text groups | `important`, `aids`, `lights`, `notes`, `seabed`, `names`, `magnetic`, `heights`, `berths`, `currents`, `other` |

Group IDs describe related rules. One class may appear under different groups depending on the matched rule. Each rule carries its own display category. The selected safety contour, qualifying isolated dangers and Display Base take precedence over hide lists and `SCAMIN`. An object can still be absent due to coverage, chart scale, date or lack of an applicable portrayal rule.

## Worked requests

These paths use the source ID `local`, NOAA cell US5NY1AI and the example `harbor` profile. Replace the layer ID with the one in `/layers`. Use `enc` for a command-line S-57 source and supply overrides directly if there are no configured profiles.

**WMS with a named profile and dusk palette**

```text
/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=local&STYLES=dusk&ENC_PROFILE=harbor&SRS=EPSG:4326&BBOX=-73.596,40.57,-73.594,40.572&WIDTH=256&HEIGHT=256&FORMAT=image/png
```

**WMTS with soundings in feet and two independent thresholds**

```text
/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetTile&LAYER=local&STYLE=standard&TILEMATRIXSET=WebMercatorQuad&TILEMATRIX=16&TILECOL=19370&TILEROW=24674&FORMAT=image/png&ENC_SHOW_GROUPS=soundings&ENC_DEPTH_UNITS=feet&ENC_SAFETY_CONTOUR=8&ENC_SAFETY_DEPTH=7
```

**Inspect the same tile at column 125, row 75**

```text
/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetFeatureInfo&LAYER=local&STYLE=standard&TILEMATRIXSET=WebMercatorQuad&TILEMATRIX=16&TILECOL=19370&TILEROW=24674&FORMAT=image/png&ENC_SHOW_GROUPS=soundings&ENC_DEPTH_UNITS=feet&ENC_SAFETY_CONTOUR=8&ENC_SAFETY_DEPTH=7&I=125&J=75&INFOFORMAT=application/json&FEATURE_COUNT=10
```

Retain all the image parameters when picking. JSON hit properties include `safety_contour_m` for the cell or `null` if unavailable. Switching between `ENC_WATER_COLORING=consistent` and `ENC_WATER_COLORING=per_cell` leaves this value, the highlighted lines and danger symbols unchanged. The known sounding above has `depth_m` of 5.6. All raw attributes keep their original units. Search and OGC API Features continue to read installed public S-57 features independently of presentation settings.

## Image response and caching

Successful map and tile responses include an `X-ENC-Presentation` header containing compact JSON. A response for the example tile can include the following values.

```json
{"min_m":10.0,"max_m":10.0,"missing":false,"update":1}
```

The minimum and maximum are selected safety contours in metres over contributing cells. They are null when no contour was selected. `missing` is true if a contributing chart cell lacks a qualifying contour. `update` is the highest contributing update number, or null for no cell. A shared metatile includes its gutter and neighbours. The summary can therefore describe more than one delivered tile and cannot identify a specific cell. Use a pick for cell-level data.

Only public WMTS tiles matching a resolved profile qualify for persistent reuse. The date and all effective values participate in the cache key. Other combinations can share identical work already in progress. See [cache behaviour](cache.md), [design](presentation-design.md) and [viewer instructions](presentation.md).
