"""Prepare the limited IHO 5.1 asset for offline application testing only."""
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import sys
from urllib.request import urlopen
from zipfile import ZipFile, ZipInfo

URL = "https://iho.int/uploads/user/pubs/standards/s-63/S-63_EN_Appendix_1_Test_Data_Set_v1.5.zip"
ARCHIVE = "056297401ce0042190f75f867008fc3c4506615f7b26d83bfe5ecbbaced96ff4"


def prepare(output, source=None):
    if source:
        data = Path(source).read_bytes()
    else:
        with urlopen(URL, timeout=90) as response:
            data = response.read(16 << 20)
    if sha256(data).hexdigest() != ARCHIVE:
        raise ValueError("Unexpected IHO Appendix 1 v1.5 archive")
    buf = BytesIO()
    with ZipFile(BytesIO(data)) as src, ZipFile(buf, "w") as dst:
        paths = ["S-63 Test 3.1/IHO SA Public Key.txt",
                 "S-63 Test 2.1/Extended Permit Files/permit.txt"]
        paths += [p for p in src.namelist() if p.startswith("S-63 Test 5.1/Encrypted/") and not p.endswith("/")]
        for path in sorted(paths):
            entry = ZipInfo(path)
            entry.create_system = 3
            entry.external_attr = 0o600 << 16
            dst.writestr(entry, src.read(path))
    output.write_bytes(buf.getvalue())
    print(sha256(buf.getvalue()).hexdigest(), output)


if __name__ == "__main__":
    prepare(Path(sys.argv[1]), *sys.argv[2:])
