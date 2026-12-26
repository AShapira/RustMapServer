# ENC presentation design

RustMapServer draws installed S-57 charts for onshore GIS and chart review. The viewer, WMS, WMTS and pixel inspection share one settings model. The feature service returns the underlying public records.

**RustMapServer is not an ECDIS.** The standards below inform the display choices. Terms such as *Standard Display* and *safety contour* describe how the server draws the chart. They imply no certification, route monitoring or assessment of safe passage.

[Viewer guide](presentation.md) · [Complete API contract](presentation-api.md) · [Deployment](deployment.md) · [Verification](offline-checks.md)

## Standards and design decisions

[IMO MSC.232(82), sections 5 and 10 and Appendix 2](https://wwwcdn.imo.org/localresources/en/KnowledgeCentre/IndexofIMOResolutions/MSCResolutions/MSC.232%2882%29.pdf) describes the information categories and depth choices. [IHO S-52 edition 6.1(.1), sections 2.3.3 and 3.2.2](https://iho.int/uploads/user/pubs/standards/s-52/S-52%20Edition%206.1.1%20-%20June%202015.pdf) describes display selection and depth portrayal. The [IHO standards register](https://iho.int/en/standards-and-specifications) distinguishes the S-57 Presentation Library edition 4.0(.4) from the S-100 ECDIS library. The implementation uses the repository's pinned OpenCPN-derived S-57 tables and procedures. These materials have their own age, coverage and licence. See [NOTICE](../NOTICE.md).

| Guidance | Application decision | How to verify |
| --- | --- | --- |
| Protect Display Base and make Standard Display readily available | Start in Standard. Keep Base within both object presets and provide an immediate restore action. Mark reductions to the usual Standard groups. | Hide a mixed class and verify the protected portion stays visible. Restore from the footer. |
| Allow additional chart information and independent text selection | Separate object groups, class overrides, general text, sounding digits and contour labels. Start with optional soundings and general text off. | Turn on geographic names, then toggle soundings. |
| Use the requested safety contour or the next deeper available line and indicate substitution | Default to 30 m. Select once per cell before scale and visibility filters. Report substitutions and missing contours. | Ask for 8 m on US5NY1AI and inspect the 10 m result. |
| Distinguish the safety depth of soundings | Provide an independent numeric field. Its initial 30 m is a product choice aligned with the initial contour. | Compare 5.6 m with safety depths of 5.6 m and 5.5 m. |
| Distinguish shallow, deep and intertidal water | Default to two water shades. Offer four with 2 m and 30 m outer thresholds. Keep drying areas distinct and provide optional patterning. | Change shades and palette, then compare the legend with charted depth areas. |
| Preserve survey, scale, time and update context | Expose the applicable chart attributes and review overlays in separate sections. | Inspect the chart source, use date ranges and compare a base file with an updated copy. |

Feet and fathoms, the simplified group IDs, profile names, local preferences, review marks, metatile reports and HTTP fields are application features. The project makes no claim that the standards prescribe these extensions or every initial boolean value. Ship sensors, route checking, alarms, tides, under-keel clearance, display calibration and S-101 portrayal are outside this scope.

## Components and request flow

```mermaid
flowchart TD
  Y[YAML settings and built-in Standard] --> P[Validated profiles]
  C[Embedded portrayal tables] --> M[Presentation discovery]
  P --> M
  M --> UI[Quick and advanced settings]
  UI --> Q[Palette, profile and ENC overrides]
  A[External WMS or WMTS client] --> Q
  Q --> R[Resolve settings and viewing day]
  P --> R
  R --> G[Layer and access checks]
  G --> T{Eligible public tile hit?}
  T -->|Yes| PNG[PNG and contour report]
  T -->|No| V[Visit permitted chart cells]
  V --> X[Select contour, context and visible rules]
  X --> D[Paint in priority order]
  X --> I[Geometric pixel inspection]
  D --> PNG
  I --> H[Hits with original attributes and contour]
  B[Decoded public features] --> F[Search and OGC API Features]
  B --> V
```

- [`src/presentation.rs`](../src/presentation.rs) defines the typed settings, enums, defaults, labels, sections, validation, grouping and temporal logic. A declaration generates both the Rust fields and the discovery descriptors. Profile patches replace whole values in a copy of the server defaults. Unknown fields fail validation.
- [`src/ogc.rs`](../src/ogc.rs) validates service and style arguments and resolves one immutable settings value per layer. A request shares it by `Arc` across map windows, metatiles and rendering. All layers in a WMS request use the same resolution day. The layer's palette is independent of its settings.
- [`src/server.rs`](../src/server.rs) serves discovery, enforces authorization and the existing work limits, selects the correct layer settings for each draw or pick, and serializes the result. The browser needs no write endpoint or server-side user session.
- [`src/render/catalogue.rs`](../src/render/catalogue.rs) extracts rules and symbols once. [`src/render/visibility.rs`](../src/render/visibility.rs) decides which feature rules to use. [`src/render/conditional.rs`](../src/render/conditional.rs) supplies the conditional drawing commands. [`src/render/identify.rs`](../src/render/identify.rs) consumes the same selection decisions.
- [`viewer/presentation.js`](../viewer/presentation.js) reads discovery, builds the controls and serializes applied changes. [`viewer/noaa.html`](../viewer/noaa.html) owns the map lifecycle. The Rust binary embeds the scripts and CSS. The local Python viewer forwards the same options and response header.

## Viewer state and interaction

The first screen contains the frequent choices. **Advanced settings** exposes seven sections and cross-section search. Search matches field labels, hints, object codes and dictionary names. Object rows show a representative group. Some classes have several rules. For those classes the UI marks mixed treatment, and the renderer decides each occurrence. Disabled Base rows explain why some features survive a group change.

| Event | Effect |
| --- | --- |
| Open settings | Clone the applied values into a draft. Focus stays within a native modal dialog. |
| Change a control | Update the draft, recalculate dependent fields and validate. The map remains unchanged. The legend uses the palette's actual colour tokens. |
| Switch units | Convert displayed depths from the canonical metre values. Keep original thresholds until edited. |
| Choose Standard or All detail | Replace the object preset and clear object overrides. Preserve labels, depth and review choices. |
| Change a group | Clear the member overrides associated with that group and record only the difference from the preset. |
| Reset a section or select a profile | Replace that section or the entire draft. Keep the dialog open. |
| Cancel or Escape | Close and discard the draft. |
| Apply | Store values locally where available, close, invalidate old requests and redraw. |
| Restore standard display | Apply the complete immutable Standard profile immediately. |

The storage key includes the discovery version, viewer pathname and layer ID. On load the viewer checks the saved defaults, field set, list membership, ranges and enum values. Storage failure leaves the session usable. The palette remains a separate map control. The viewer emits differences from the server default, including explicit empty lists when necessary. It fixes the UTC date once per view. Switching WMS and WMTS, retrying individual images and opening the inspector all retain the effective parameters. A map click reuses the exact displayed image URL, adding the pick operation and pixel.

The current render generation owns the canvas, review status, statistics and protected notices. Old results cannot replace a newer view. A server revision change stops the mosaic and asks the user to reload. The narrow-screen dialog fills the viewport, uses a wrapping section list and scrolls the fields separately from the action buttons. Disabled actions, inline validation, focus outlines and textual status supplement colour.

## Chart selection and visibility

1. Apply normal chart coverage, cell ordering, usage and compilation-scale selection. `SCAMIN` only affects individual objects. Disabling it does not load every cell at a continental scale. Mask the result by coverage polygons and exclusions.
2. Resolve temporal eligibility for the installed chart edition. Intersect the inclusive viewing interval with full dates in `DATSTA`, `DATEND`, `PERSTA` and `PEREND`. For paired periodic values, test the remaining interval against a recurring season, including seasons and intervals crossing New Year. Support annual month/day and month-only encodings as defined by [IHO S-57 Appendix A chapter 2, attributes 85, 86, 118 and 119](https://iho.int/uploads/user/pubs/standards/s-57/31ApAch2.pdf#page=166). Unusable limits impose no restriction. An incomplete recurring pair imposes no seasonal restriction.
3. Find the effective contour and construct a request-local spatial index over active `DEPARE` and `DRGARE` polygons with a known lower bound. Unwrap longitudes consistently within the cell and test rings including holes.
4. Match the most specific applicable lookup for geometry, attributes and symbol mode. The five tables are Simplified, Paper, Lines, Plain and Symbolized. Ignore unrelated metadata and treat survey quality as a separate overlay. Use the embedded fallback for unrecognized chart classes only when requested.
5. Protect matched Display Base rules, the selected safety line and qualifying deep-water isolated dangers. For other features enforce `SCAMIN`, then class overrides, group overrides and the matched display category. Additional shallow-water danger emphasis is optional. A zero-depth line belongs to the Standard drying group. A text-only rule with all its label commands disabled produces no pick.
6. Resolve priority and spatial edge ownership **after** filtering. Hidden edges cannot suppress visible lower-priority strokes. Draw areas, lines, symbols, contextual annotations, coverage and review marks. Place labels using collision checks before applying the cell mask.

The XML comment on each lookup supplies a viewing group number. The application maps ranges and explicit class exceptions into 18 groups. For example, lateral buoys belong to aids, `LIGHTS` has its own group, and `33010` represents soundings. The rule's category determines its initial visibility. An explicit class override affects all eligible rules for that class. The catalogue also exposes a representative group for the user interface. The group IDs are documented in the [API](presentation-api.md#group-ids).

Pixel inspection ranks nearby points, lines and containing polygons against the same scale, time, coverage and class selection. Tile inspection uses the metatile geometry and pixel offset. The hit test uses source geometry. Label collisions, displaced symbols, sector legs, patterns, annotation marks and correction overlays have no independent hit targets. The separate public feature API continues to support search even when the associated objects are suppressed on screen.

## Depth model

All thresholds, geometry and raw attributes stay in metres. The optional units conversion happens when formatting depth values. Heights and clearances use their original metric conventions. The renderer compares unrounded source values with the safety depth before choosing emphasized or ordinary digit glyphs.

For each active cell, consider linear `DEPCNT.VALDCO` and `DEPARE.DRVAL1` values. Select the minimum available value greater than or equal to the request. The selection spans the whole cell, so panning inside a cell does not change the chosen value. Ignore scale suppression for the selected line. Never synthesize an interpolated contour. When no qualifying line exists, retain a missing flag and use the requested depth for area classification and danger context.

For depth and dredged area fills, let **L** be the area's lower bound and **S** the colour cutoff. With `water_coloring: consistent` (the default), **S** is the requested safety contour across all cells. With `per_cell`, **S** is the selected contour in that cell or the request if none qualifies. The first matching condition wins.

| Condition | Colour token |
| --- | --- |
| Lower bound missing | `NODTA` |
| L below zero and upper bound missing or at most zero | `DEPIT` |
| L below S and either two shades or L below the shallow cutoff | `DEPVS` |
| L below S | `DEPMS` |
| Four shades and L below the deep cutoff | `DEPMD` |
| Remaining water | `DEPDW` |

The optional shallow pattern applies to `DEPVS` and `DEPMS`. Dredged areas retain their own treatment. In Per cell mode a next-deeper selection can exceed the requested deep cutoff and eliminate a band. The legend marks the variable cutoff as **Cell contour**. In either mode the image response header reports the range of selected contour lines over cells processed, excluding overlay-only cells. A fine-scale cell may subsequently cover a coarser one. Inspect a feature for its individual cell's value.

### Dangers and accuracy

Danger checks always use the selected cell contour, falling back to the request. For `WRECKS`, `OBSTRN` and `UWTROC` the implementation considers water-level codes, known or missing least depth and surrounding depth. Qualifying objects with depth at or shallower than this threshold, or unknown depth, are emphasized when the containing active water area starts at or deeper than the threshold. The optional shallow-water setting also considers non-drying shallower areas. Lines and polygons use sampled vertices, with the outer ring for polygons. The method can miss a crossing between vertices or context beyond a cell boundary. It does not implement every Presentation Library danger case.

Survey quality patterns use `M_QUAL.CATZOC`. Positional quality uses available point and edge quality. Cell coverage outlines and scale-boundary symbols follow chart limits. The overscale pattern uses the chart's compilation scale. Full sector lines use nominal nautical-mile range and the map scale, clipped before dash generation. Source-cell coverage, nominal range availability and local projection constrain the result.

## Dates and correction review

[The decoder](../src/chart/decoder.rs) validates the full update chain and records whether a numbered update follows the base. Ordinary draws, index scans, pixel inspection and feature queries skip historical comparison. When a draw requests review and no overlay is available, the decoder opens the same exchange through the penultimate state in GDAL memory. It verifies the edition and update number before comparing with the current features. A reissued base with no pending numbered file has no review overlay.

Comparison groups complete multipart records by class and record ID. New, changed and removed records yield a separate list with geometry and a change marker. Changed records use their current geometry. Removed records use the previous geometry. Comparison can include geometry changes propagated from updated edges. No previous object attributes are exposed as feature data. The overlay is independent of current class visibility and constrained by the current cell mask. It is a visual review of the last increment. It cannot reconstruct older editions, compare arbitrary dates or display a cancelled cell.

## Cache isolation and deployment

The renderer never stores mariner selections in a decoded cell. The [public cache](cache.md) stores correction geometry separately on disk and charges it to the resident cell once loaded. Failed comparisons can be retried. Protected exchanges prepare the overlay only for the requesting draw while the authenticated transfer files are in memory. Comparison can temporarily hold two decoded feature sets. The in-memory R-tree and painting allocations belong to a draw or inspection and are released with it.

[The tile cache](../src/tiles.rs) keys a public draw by chart generation, renderer and asset revision, palette, serialized settings including effective date, zoom and aligned tile group. A quadrant adds row and column. Sorted sets, typed numbers and canonical zero give stable keys. Identical effective settings may share an in-flight draw. A public tile can enter disk storage only when its settings equal a resolved named profile. The stored payload pairs a compact report with the PNG so cache hits preserve contour notices.

WMS draws each view. Mixed and protected charts bypass persistent chart and image storage. Presentation selection never grants access, suppresses protected notices or changes the exported public feature collections. The application serves its own assets without third-party scripts, map calls or font services. Profiles and settings changes take effect after a process restart. See [cache management](cache.md) and [warm-up](operations.md#automatic-cache-warming).

## Verification and limits

| Evidence | Coverage |
| --- | --- |
| Rust settings and rendering tests | Discovery, validation, profile inheritance, canonical representation, dates, units, drying line, contour fallback, area colours, protected dangers, survey quality and picking |
| [Configured HTTP tests](../tests/configured.py) | Style advertisements, override precedence, simultaneous settings, disk eligibility, service restarts, sample layers, warm-up and source changes |
| [Chromium tests](../tests/viewer.py) | Draft cancellation, validation, search by class, unit switching, persistence, restore, narrow screens, tile and pick propagation |
| [Live tests](../tests/live.py) | Service authentication, known soundings, protected transfers, warning pixels and tile boundaries |
| [Reference scenes](../src/render/reference_tests.rs) | Seven Standard Display image regressions and seven comparisons against separately recorded OpenCPN and plugin scenes with explicit settings |

Run the fixtures and inspect [recorded checks](offline-checks.md) before accepting a new catalogue or renderer. Remaining limitations include incomplete conditional procedures in the source tables, approximate group mappings and text formatting, collisions, differing cell contours, vertex-based danger context, scale boundaries drawn at coverage limits, incomplete seasonal pairs and latest-increment review only. Results depend on chart completeness. The image comparisons measure rendering changes on the recorded scenes. They do not establish S-52 or OGC conformance. Test capacity separately with the intended site workload.
