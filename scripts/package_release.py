from pathlib import Path
import hashlib
import os
import shutil
import zipfile

proj = Path(__file__).resolve().parents[1]
root = Path(os.environ.get("LINEAGEFS_WORKSPACE", proj.parent))
rel = root / "release"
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

copy_if_exists(proj / "target/release/lineagefs-daemon.exe", rel / "lineagefs-daemon.exe")
copy_if_exists(proj / "packages/shell-desktop/src-tauri/target/debug/lineagefs-desktop.exe", rel / "lineagefs-desktop.exe")
copy_if_exists(proj / "packages/shell-desktop/src-tauri/target/release/lineagefs-desktop.exe", rel / "lineagefs-desktop.exe")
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

copy_if_exists(proj / "LICENSE", rel / "LICENSE")
copy_if_exists(proj / "CHANGELOG.md", rel / "CHANGELOG.md")

docs = rel / "docs"
docs.mkdir(exist_ok=True)
for p in root.glob("LineageFS-*.md"):
    shutil.copy2(p, docs / p.name)
    print("copied doc", p.name)

lines = []
for p in sorted(rel.rglob("*")):
    if p.is_file() and p.name != "SHA256SUMS.txt" and not p.name.endswith(("-shm", "-wal")):
        h = hashlib.sha256(p.read_bytes()).hexdigest()
        lines.append(f"{h}  {p.relative_to(rel).as_posix()}")
(rel / "SHA256SUMS.txt").write_bytes((chr(10).join(lines) + chr(10)).encode("utf-8"))
print("wrote SHA256SUMS.txt with", len(lines), "entries")
