# RustMapServer notices

RustMapServer is free software under the GNU General Public License, version 3 or (at your option) any later version. See [LICENSE](LICENSE). The program comes without warranty. This viewer is for software testing and chart inspection. **Do not use it for navigation.**

## Source and changes

RustMapServer 0.5.0 builds on the [standalone server from geoserver-enc-plugin 0.11.0](https://github.com/AShapira/geoserver-enc-plugin/tree/01bb888540a2bdb20118c7422956ec8c88e6cf20/standalone), distributed under GPL-2.0-or-later. Changes in December 2026 include the standalone build, YAML configuration, source selection, disk caching, browser directory, viewers, configurable ENC presentation, S-57 object search, OGC API Features, request scheduling, telemetry and deployment files. The imported style compiler in tools/ comes from the same project. Its default output directory was changed for this repository. It now bundles additional patterns, line styles and vector symbols for the selectable portrayal tables.

The [source repository](https://github.com/AShapira/RustMapServer) includes build instructions, locked versions and style inputs. For a published image, open the [matching release](https://github.com/AShapira/RustMapServer/releases) by version for the corresponding source archive including Rust dependency sources. See [building from source](docs/source.md).

## Chart portrayal

The XML, CSV and PNG files under portrayal/upstream are unmodified [OpenCPN resources](https://github.com/OpenCPN/OpenCPN/tree/8c8d64570a80e0791e3b7c0a1a88f9315eea09e7/data/s57data). Copyright 2010 Pavel Kalian and David S. Register, 2000–2001 Sylvain Duclos. [OpenCPN lists these under GPL-2.0-or-later](https://github.com/OpenCPN/OpenCPN/blob/8c8d64570a80e0791e3b7c0a1a88f9315eea09e7/data/copyright#L115-L119). The original license and source hashes are in portrayal/upstream/COPYING and manifest.json. The generated styles, cropped symbols and HPGL renderings inherit the original GPL-2.0-or-later grant.

The conditional rendering procedures adapt S52GraphicFactory and EncFunctionFactory from the GeoServer plugin and [OpenCPN 5.12.4 s52cnsy.cpp and s52plib.cpp](https://github.com/OpenCPN/OpenCPN/tree/37fd0cddb7334fe489e9f18aa163977a9c5c84f7/libs/s52plib/src). Copyright David S. Register, Sylvain Duclos and contributors, GPL-2.0-or-later. The recorded comparisons used the Ubuntu OpenCPN 5.12.4 application and NOAA ENC data. No IHO conformance or endorsement is implied.

## Other components and data

* The embedded DejaVu fonts retain their [Bitstream Vera and Arev notices](DejaVu-LICENSE.txt).
* The container includes Rust dependency notices under /usr/share/doc/enc-server/crates. Supplemental MIT texts in licenses/ come from [rust-gdal](https://github.com/georust/gdal/blob/0b06a50a7d19ddd44f77e8c91599fd2d4384b12a/LICENSE.txt) and [rstar](https://github.com/georust/rstar/blob/c8c5bf9e41468281d030869d409e3f67f1aaf5b7/LICENSE-MIT) at their packaged revisions. The image includes GDAL, libgeotiff and PROJ notices under /usr/share/doc/enc-server/native. The Alpine package database records the runtime packages and licenses. The image build adapts the gdal 0.19.0 raster bindings for GDAL 3.13 (UInt8 and the new buffer-type flag).
* Supply [NOAA ENC data](https://charts.noaa.gov/ENCs/ENCs.shtml) or other charts separately. Respect provider notices, permissions and updates. No chart delivery, permit or IHO test exchange is included. The [IHO test conditions](deploy/image/IHO-TEST-NOTICE.txt) apply separately to an optional mounted test copy.
