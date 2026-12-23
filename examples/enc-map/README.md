# Standalone ENC web client

Chart explorer shows how to discover and display RustMapServer charts from a separate web application. It reads WMS 1.3.0 GetCapabilities for layer names, titles, extents and styles. If WMTS 1.0.0 advertises the same layer on the WebMercatorQuad grid, you can switch between maps and tiles.

**For onshore testing only. Do not use for navigation.**

## Run locally

Start RustMapServer with chart data and a reachable WMS endpoint. The demo defaults to `http://127.0.0.1:8080`. From this directory, run the following command with Python 3.

```sh
python3 serve.py
```

On Windows, use `py -3 serve.py`. Open [Chart explorer](http://127.0.0.1:8792/) in a modern browser. Use normal Chromium mode in Microsoft Edge. Press Ctrl+C in the terminal to stop the demo.

To use another server or avoid a port conflict, specify the server base URL and a free local port. For example, if RustMapServer listens on port 8791, run the following command and open [port 8793](http://127.0.0.1:8793/).

```sh
python3 serve.py --upstream http://127.0.0.1:8791 --port 8793
```

Use the base URL including any reverse proxy prefix. Omit the final `/wms` or `/wmts`. The Python helper listens on IPv4 loopback and forwards requests for those two routes to the configured server. This keeps browser requests on one origin without changing the server's CORS settings. Use a trusted server that accepts unauthenticated requests.

## Check chart coverage

1. Compare the layer list with the named layers in [WMS GetCapabilities](http://127.0.0.1:8792/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities). Use the refresh button to repeat discovery.
2. Select a layer and a view. Drag to pan, scroll or use **+** and **−** to zoom, and press **Home** with the map focused to restore the selected view.
3. Click a chart object. The first GetFeatureInfo result shows the source layer, cell and object class. This works independently of the optional OGC API Features service.
4. Switch to **WMTS** when available and check the same location. The style menu lists the palettes and [named presentation profiles](../../docs/presentation-api.md#request-precedence) the active service advertises.

An advertised extent can contain gaps, and detailed charts may disappear at small scales. The optional `bookmarks` in `map.js` supply starting views for some datasets. Each entry uses `[label, longitude, latitude, zoom]`. For layers without a matching bookmark, the client tries progressively closer views around the extent center. If the chart is still blank, choose **Layer extent** and zoom into a covered area, or add a bookmark for your data.

## Air-gapped use

Copy this directory to the machine running the browser. Only `serve.py`, `index.html`, `map.js` and `style.css` are needed at runtime. The demo uses the Python standard library and local browser assets. It needs no package installation, build step or internet connection. Supply RustMapServer and chart data separately on the same machine or a reachable internal network.
