# Chart settings

Use the viewer for onshore chart review. **Do not use it for navigation.** The viewer provides no route checks, vessel clearance calculations or alarms.

Open a layer and choose **Chart settings** at the top right. On small screens, look for the sliders icon beside the colour palette. The same controls work with WMS and WMTS.

![Quick settings open beside a NOAA chart of Long Island, with the Standard profile selected](images/chart-settings.png)

## Start with a clear chart

1. Leave **Chart detail** on **Standard** for the usual chart objects, including the coastline, buoys, beacons and lights. **All** adds other chart information. Labels, survey quality and review overlays have their own controls.
2. Switch on **Depth soundings** to see individual measured depths. **Depth contours** adds other charted depth lines. The selected safety contour stays visible when available. Turn on **Place names** if you want geographic labels.
3. Pick **Depth units** and enter the **Safety contour** in those units. Check the unit next to the input. Changing units converts the values already entered.
4. Choose **Apply**. Click a chart object to check its cell’s safety contour. Use **Cancel**, the close button or Escape to discard edits before applying.

The **Profile** menu appears when the operator has supplied additional settings. Selecting a profile fills the chart settings. The **Standard** and **All** detail buttons clear object overrides and keep your depth and text choices. **Custom** opens the object list. The day, dusk and night palettes are always available above the map.

The browser remembers applied settings for this viewer path and layer when local storage is available. They carry over when you switch between a single image and tiles. A change to the server's default values clears the saved selection on the next load. Other browsers and other layers have their own settings.

## Show borders and names

When the [offline basemap](basemap.md) includes Overture Divisions, open **Chart settings → Basemap**. Select **Land borders**, **Maritime borders**, **Country names** and **Cities** independently, then choose **Apply**. The browser remembers these choices separately from chart profiles. **Chart place names** controls labels inside the nautical chart.

Solid lines show land borders. Blue dashes show shared maritime borders and, from zoom 5, outer territorial limits where available. Dots mark disputed boundaries. Capital cities have a ring marker. Zoom in for more city names or zoom out to see countries. The viewer leaves out names that would overlap. Chart coverage takes priority over the background.

## Understand the depth colours

The built-in Standard profile uses metres, two water shades and a requested safety contour of 30 m. That value is a display default. It gives no assurance about a vessel's clearance.

By default **Water coloring → Consistent** uses the requested safety contour for all cells. Two areas with the same charted depth range get the same shade. Areas with different depth ranges can still differ in colour.

The server looks for the requested depth line in **each chart cell**. If you enter 8 m and the available lines are 5 m and 10 m, the chart highlights 10 m. Another cell may have an 8 m line. Both cells still use 8 m for colours in Consistent mode.

To restore the earlier behaviour, open **Chart settings → Water depth**, set **Water coloring** to **Per cell** and choose **Apply**. This uses each cell’s highlighted contour for colours, which can create a visible change along a chart edge. When no line is deep enough, both modes use the request for colours and draw no substitute line. Switching modes leaves contour lines, danger symbols and object details unchanged.

**Safety depth** controls emphasis on individual soundings. With a safety depth of 7 m, a sounding of 7 m is emphasized and one of 8 m is not. Changing this field leaves the contour selection intact. Turn on soundings to see the effect.

![Advanced Depths settings with a four-colour legend and separate safety contour and safety depth values](images/chart-depths.png)

In **Advanced settings → Depths**, set **Water shades** to **4** to edit the shallow and deep cutoffs. For example, shallow 2 m, safety contour 8 m and deep 20 m produce up to four bands. The legend previews the cutoffs in the current palette. In Per cell mode, **Cell contour** marks the variable cutoff. Equal cutoffs can merge bands. Intertidal areas have their own colour. The optional shallow pattern follows the water colours.

Soundings and contour labels use the selected depth units. Height, vertical clearance, range and scale retain their own units. Click an object to see its chart, update and selected contour. The expandable **S-57 attributes** list keeps the original values.

## Find a specific setting

Choose **Advanced settings**. Type a setting, object name or code such as `BOYLAT` in the search box. Clear the box or choose a section to return to its controls. The quick and advanced views edit the same draft.

| Section | What you can do |
| --- | --- |
| Depths | Choose units, the safety contour, safety depth and two or four water shades. Set the shallow and deep cutoffs, pattern, contour labels and optional shallow-water danger symbols. |
| Objects | Expand a group with its arrow. Select a whole group or individual classes. A partial check means some children have overrides. Changing the group clears its individual choices. |
| Text | Choose None, Important, All or Custom. Mix names, navigation aids, lights, notes, seabed, bearings and other label groups. Prefer national names when the chart supplies them. |
| Symbols | Switch between simplified and paper chart point symbols and plain or symbolized boundaries. Extend light sector lines or mark unrecognized objects. |
| Accuracy | Adjust minimum display scale filtering, survey quality, low positional accuracy marks, chart coverage and overscale patterns. Mark objects carrying extra information or document references. |
| Dates | Leave both fields empty for today in UTC. Choose a date or an inclusive interval. Optionally mark date-dependent objects. The server uses the edition and updates currently installed. |
| Updates | Highlight the latest applied correction. Orange marks identify new or changed objects. Crossed marks and dashed outlines indicate removals. A base file alone provides no previous state to compare. |

For a less cluttered inspection of navigation aids, leave **Buoys and beacons** on, open **Objects**, search for `BOYLAT` and clear **Buoy, lateral**. Choose **Text → Names and numbers of navigation aids** to label the remaining aids where the chart provides names. Apply the draft. Use the **Reduced detail** button to restore the built-in settings.

## Restore settings

- **Reset** at the end of an advanced section replaces that section with the server defaults in the draft.
- **Server defaults** appears when the operator chose different defaults. It fills the entire draft. Choose **Apply** to use it.
- **Restore standard display** immediately resets all presentation settings, including depths, units, dates and review overlays. The reduced-detail warning offers the same action. The map position and palette stay in place.

## When an object seems to be missing

Zoom in first. Chart selection and the object's minimum display scale can both limit detail. Check the viewing date, object group, class and text group. Label collisions can suppress individual labels. A control can also refer to an object absent from the installed charts.

**Base** rows are protected. **Mixed rules** means the same class has different treatment depending on geometry, attributes or safety context. Hiding a class leaves protected objects visible. The drying line is separate from additional depth contours. Survey quality depends on encoded zones of confidence. Turning on information and document marks identifies references without opening any external files.

Clicking the map checks eligible geometry near that pixel. [**Search objects**](services.md#search-chart-objects) queries the underlying public S-57 data, so it can find an object hidden by display settings. The latest correction overlay has no separate pick targets. A removed object is absent from the installed data.

See the [API and configuration reference](presentation-api.md) for every field and the [design notes](presentation-design.md) for chart interpretation and limitations.
