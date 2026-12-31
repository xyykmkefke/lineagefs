import sys
from pathlib import Path
import hashlib
import os
import re
import shutil
import zipfile

try:
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
except Exception:
    pass

proj = Path(__file__).resolve().parents[1]
root = Path(os.environ.get("LINEAGEFS_WORKSPACE", proj.parent))
rel = Path(os.environ.get("LINEAGEFS_RELEASE_DIR", root / "release"))
rel.mkdir(parents=True, exist_ok=True)

def copy_if_exists(src: Path, dst: Path):
    if src.exists():
        if dst.exists() and hashlib.sha256(src.read_bytes()).hexdigest() == hashlib.sha256(dst.read_bytes()).hexdigest():
            print("unchanged", dst)
            return
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)
        print("copied", src, "->", dst)
    else:
        print("missing", src)

cargo_toml = (proj / "Cargo.toml").read_text(encoding="utf-8")
version_match = re.search(r'\[workspace\.package\](.*?)(?:\n\[|\Z)', cargo_toml, re.S)
version = re.search(r'^version\s*=\s*"([^"]+)"', version_match.group(1), re.M).group(1) if version_match else "0.0.0"
print("packaging version", version)

tauri = proj / "packages/shell-desktop/src-tauri"
current_installers = {f"LineageFS_{version}_x64-setup.exe", f"LineageFS_{version}_x64_en-US.msi"}
for pattern in ("LineageFS_*_x64-setup.exe", "LineageFS_*_x64_en-US.msi"):
    for old in rel.glob(pattern):
        if old.name not in current_installers:
            old.unlink()
            print("removed stale", old.name)
copy_if_exists(proj / "target/release/lineagefs-daemon.exe", rel / "lineagefs-daemon.exe")
copy_if_exists(tauri / "target/release/lineagefs-desktop.exe", rel / "lineagefs-desktop.exe")
copy_if_exists(tauri / f"target/release/bundle/nsis/LineageFS_{version}_x64-setup.exe", rel / f"LineageFS_{version}_x64-setup.exe")
copy_if_exists(tauri / f"target/release/bundle/msi/LineageFS_{version}_x64_en-US.msi", rel / f"LineageFS_{version}_x64_en-US.msi")
# release/demo.db is generated separately with release-relative paths:
#   cd release && ./lineagefs-daemon.exe scan --root demo_data --db demo.db --json

def zip_dir(src: Path, out: Path):
    if not src.exists():
        print("missing", src)
        return
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for p in src.rglob("*"):
            if p.is_file():
                z.write(p, p.relative_to(src.parent))
    print("zipped", src, "->", out, out.stat().st_size)

zip_dir(proj / "packages/lighttable-web/dist", rel / "lighttable-web-dist.zip")
dist_dst = rel / "lighttable-web-dist"
if (proj / "packages/lighttable-web/dist").exists():
    if dist_dst.exists():
        shutil.rmtree(dist_dst)
    shutil.copytree(proj / "packages/lighttable-web/dist", dist_dst)
    print("synced", dist_dst)
zip_dir(proj / "demo_data", rel / "demo_data.zip")

def build_portable_zip():
    out = rel / "LineageFS-portable-win64.zip"
    tmp = out.with_suffix(".zip.tmp")
    prefix = "LineageFS"
    with zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as z:
        for name in ["lineagefs-desktop.exe", "lineagefs-daemon.exe", "README.txt"]:
            p = rel / name
            if p.exists():
                z.write(p, f"{prefix}/{name}")
        for src, arc in [
            (proj / "packages/lighttable-web/dist", f"{prefix}/packages/lighttable-web/dist"),
            (proj / "demo_data", f"{prefix}/demo_data"),
        ]:
            if src.exists():
                for p in sorted(src.rglob("*")):
                    if p.is_file():
                        z.write(p, f"{arc}/{p.relative_to(src).as_posix()}")
    tmp.replace(out)
    print("built portable zip", out, out.stat().st_size)

copy_if_exists(proj / "LICENSE", rel / "LICENSE")
copy_if_exists(proj / "CHANGELOG.md", rel / "CHANGELOG.md")
copy_if_exists(proj / "scripts/release_README.txt", rel / "README.txt")

build_portable_zip()

extra_dir = os.environ.get("LINEAGEFS_EXTRA_ASSETS", "").strip()
if extra_dir and Path(extra_dir).is_dir():
    for extra in sorted(Path(extra_dir).glob("*")):
        if extra.is_file():
            shutil.copy2(extra, rel / extra.name)
            print("copied extra asset", extra.name)

import subprocess
sbom_proc = subprocess.run([sys.executable, str(proj / "scripts/generate_sbom.py"), "--out", str(rel / "sbom.cdx.json")], check=False)
if sbom_proc.returncode != 0:
    print("warning: sbom generation failed", sbom_proc.returncode)

docs = rel / "docs"
docs.mkdir(exist_ok=True)
doc_src = root if list(root.glob("LineageFS-*.md")) else proj / "docs"
for p in sorted(doc_src.glob("LineageFS-*.md")):
    shutil.copy2(p, docs / p.name)
    print("copied doc", p.name)

lines = []
for p in sorted(rel.rglob("*")):
    if p.is_file() and p.name != "SHA256SUMS.txt" and not p.name.endswith(("-shm", "-wal")):
        h = hashlib.sha256(p.read_bytes()).hexdigest()
        lines.append(f"{h}  {p.relative_to(rel).as_posix()}")
(rel / "SHA256SUMS.txt").write_bytes((chr(10).join(lines) + chr(10)).encode("utf-8"))
print("wrote SHA256SUMS.txt with", len(lines), "entries")
