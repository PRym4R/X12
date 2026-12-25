"""Build the allowlisted source ZIP without accessing the network."""
import hashlib
from pathlib import Path
import re
import zipfile

root = Path(__file__).resolve().parent.parent
name = "x12-0.1.0"
out = root / "target"
out.mkdir(exist_ok=True)
archive = out / (name + ".zip")
paths = (root / "tools/release-files.txt").read_text().splitlines()
files = {}
for rel in sorted(paths):
    p = root / rel
    if not p.is_file() or p.resolve() != p or not p.is_relative_to(root) or rel in files:
        raise ValueError(rel)
    data = p.read_bytes()
    if rel == "scripts/demo.ps1":
        # Strip the developer's optional machine-local QEMU fallback.
        data = re.sub(rb"(?m)^    \$Qemu=Join-Path \$HOME .*?$",
                      b"    throw 'Install QEMU or supply -Qemu with its path.'", data)
    if p.suffix != ".png":
        data = data.replace(b"\r\n", b"\n")
        data.decode("utf-8")
    files[rel] = data

for rel, data in files.items():
    if rel.endswith(".md"):
        for link in re.findall(r"\]\(([^)]+)\)", data.decode()):
            link = link.split("#")[0]
            if link and "://" not in link:
                dest = (root / rel).parent.joinpath(link).resolve().relative_to(root)
                if dest.as_posix() not in files:
                    raise ValueError((rel, link))

files["SHA256SUMS"] = "".join(
    f"{hashlib.sha256(data).hexdigest()}  {rel}\n" for rel, data in files.items()
).encode()
with zipfile.ZipFile(archive, "w") as z:
    for rel, data in files.items():
        info = zipfile.ZipInfo(f"{name}/{rel}", (2026, 1, 1, 0, 0, 0))
        info.create_system = 3
        info.external_attr = 0o100644 << 16
        z.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
digest = hashlib.sha256(archive.read_bytes()).hexdigest()
archive.with_suffix(".zip.sha256").write_bytes(f"{digest}  {archive.name}\n".encode())
print(archive.name, len(files), "files", digest)
