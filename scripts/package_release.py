import sys
from pathlib import Path
import hashlib
import os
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

tauri = proj / "packages/shell-desktop/src-tauri"
copy_if_exists(proj / "target/release/lineagefs-daemon.exe", rel / "lineagefs-daemon.exe")
copy_if_exists(tauri / "target/release/lineagefs-desktop.exe", rel / "lineagefs-desktop.exe")
copy_if_exists(tauri / "target/release/bundle/nsis/LineageFS_0.1.0_x64-setup.exe", rel / "LineageFS_0.1.0_x64-setup.exe")
copy_if_exists(tauri / "target/release/bundle/msi/LineageFS_0.1.0_x64_en-US.msi", rel / "LineageFS_0.1.0_x64_en-US.msi")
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

build_portable_zip()

copy_if_exists(proj / "LICENSE", rel / "LICENSE")
copy_if_exists(proj / "CHANGELOG.md", rel / "CHANGELOG.md")
copy_if_exists(proj / "scripts/release_README.txt", rel / "README.txt")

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
