#!/bin/sh
# Temporary replacement for Alpine sqlite-libs. Only the runtime library ships.
set -eu
curl -fsSL --retry 4 -o sqlite.tar.gz https://sqlite.org/2026/sqlite-autoconf-3550000.tar.gz
echo '1d9c4569215c99f8e8e1c4a8aa405a89105de45bb1ce010a6bfba9dfa74049e8  sqlite.tar.gz' | sha256sum -c -
tar xzf sqlite.tar.gz --strip-components=1 sqlite-autoconf-3550000/sqlite3.c

# Compile the amalgamation directly. FTS modules are opt-in. GDAL needs column
# metadata and GeoPackage spatial filters use R-tree virtual tables.
lib=/runtime/usr/lib
mkdir -p "$lib"
cc -O2 -DNDEBUG -fPIC -shared -DSQLITE_ENABLE_RTREE -DSQLITE_ENABLE_COLUMN_METADATA \
    -DSQLITE_ENABLE_MATH_FUNCTIONS -Wl,-soname,libsqlite3.so.0,-z,defs,-z,relro,-z,now \
    -o "$lib/libsqlite3.so.3.55.0" sqlite3.c -lm -ldl -pthread
strip --strip-unneeded "$lib/libsqlite3.so.3.55.0"
ln -s libsqlite3.so.3.55.0 "$lib/libsqlite3.so.0"

# Exercise the same shared object GDAL and PROJ will load in the final image.
LD_LIBRARY_PATH="$lib" python3 - <<'PY'
from pathlib import Path
import sqlite3

db = sqlite3.connect(":memory:")
if "/runtime/usr/lib/libsqlite3.so.3.55.0" not in Path("/proc/self/maps").read_text():
    raise SystemExit("Test did not load the runtime library")
if sqlite3.sqlite_version != "3.55.0" or db.execute(
        "SELECT sqlite_compileoption_used('ENABLE_FTS5')").fetchone()[0]:
    raise SystemExit("Unexpected SQLite version or FTS5 enabled")
db.execute("CREATE VIRTUAL TABLE spatial USING rtree(id, xmin, xmax, ymin, ymax)")
try:
    db.execute("CREATE VIRTUAL TABLE words USING fts5(term)")
except sqlite3.OperationalError as exc:
    if str(exc) != "no such module: fts5":
        raise
else:
    raise SystemExit("FTS5 is available")
print(f"SQLite {sqlite3.sqlite_version} verified with R-tree and without FTS5")
PY

# Bind the successful test to the exact file the archive check will inspect.
cd /runtime
mkdir -p usr/share/doc/enc-server/native
sha256sum usr/lib/libsqlite3.so.3.55.0 > usr/share/doc/enc-server/native/sqlite-no-fts5.sha256
