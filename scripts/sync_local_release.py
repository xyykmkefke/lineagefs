#!/usr/bin/env python3
"""Download a published GitHub release and sync it into the local release/ folder.

Steps:
  * download release assets for the workspace version (or --assets-dir)
  * verify downloaded assets against the release's own SHA256SUMS.txt
  * replace binaries/installers/README/CHANGELOG/LICENSE, extract web dist and demo data
  * rescan demo.db with the release daemon using release-relative paths
  * sync Chinese docs from the workspace and regenerate SHA256SUMS.txt
  * run scripts/validate_release.py against the synced folder
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
import zipfile
from datetime import datetime
from pathlib import Path

try:
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")
except Exception:
    pass

HERE = Path(__file__).resolve().parent
PROJ = HERE.parent
sys.path.insert(0, str(HERE))
from validate_release import parse_sha256sums, read_workspace_version, required_assets, validate  # noqa: E402


def repo_slug(proj: Path, explicit: str) -> str:
    if explicit:
        return explicit
    env = os.environ.get("LINEAGEFS_REPO", "").strip()
    if env:
        return env
    proc = subprocess.run(
        ["git", "remote", "get-url", "origin"],
        cwd=str(proj),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    url = (proc.stdout or "").strip()
    match = re.search(r"github\.com[:/]([^/\s]+/[^/\s]+?)(?:\.git)?$", url)
    if not match:
        raise SystemExit("cannot determine GitHub repo; pass --repo owner/repo or set LINEAGEFS_REPO")
    return match.group(1)


def download_assets(repo: str, version: str, assets_dir: Path) -> None:
    assets_dir.mkdir(parents=True, exist_ok=True)
    cmd = [
        "gh",
        "release",
        "download",
        f"v{version}",
        "--repo",
        repo,
        "--dir",
        str(assets_dir),
        "--clobber",
    ]
    last_err = ""
    for attempt in range(1, 4):
        proc = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
        if proc.returncode == 0:
            return
        last_err = (proc.stderr or proc.stdout or "").strip()[-400:]
        print(f"[sync] gh release download failed (attempt {attempt}/3): {last_err}")
        time.sleep(2 * attempt)
    raise SystemExit(f"failed to download release v{version} from {repo}: {last_err}")


def verify_upstream_assets(assets_dir: Path, version: str) -> None:
    sums_path = assets_dir / "SHA256SUMS.txt"
    entries, issues = parse_sha256sums(sums_path)
    if issues:
        raise SystemExit("upstream SHA256SUMS.txt invalid: " + "; ".join(issues))
    for path in sorted(assets_dir.iterdir()):
        if not path.is_file() or path.name == "SHA256SUMS.txt":
            continue
        expected = entries.get(path.name)
        if not expected:
            raise SystemExit(f"downloaded asset not listed in upstream SHA256SUMS.txt: {path.name}")
        actual = hashlib.sha256(path.read_bytes()).hexdigest()
        if actual != expected:
            raise SystemExit(f"downloaded asset checksum mismatch: {path.name}")
    print(f"[sync] verified {len([p for p in assets_dir.iterdir() if p.is_file()]) - 1} downloaded assets against upstream SHA256SUMS.txt")


def safe_extract_zip(zip_path: Path, dest_parent: Path, preserve_mtime: bool) -> None:
    root = dest_parent.resolve()
    with zipfile.ZipFile(zip_path) as zf:
        for info in zf.infolist():
            target = (dest_parent / info.filename).resolve()
            if root != target and root not in target.parents:
                raise SystemExit(f"refusing unsafe zip entry {info.filename!r} in {zip_path.name}")
            if info.is_dir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(zf.read(info))
            if preserve_mtime:
                ts = datetime(*info.date_time).timestamp()
                os.utime(target, (ts, ts))


def sync_docs(rel: Path, proj: Path) -> None:
    root = Path(os.environ.get("LINEAGEFS_WORKSPACE", proj.parent))
    doc_src = root if list(root.glob("LineageFS-*.md")) else proj / "docs"
    docs = rel / "docs"
    if docs.exists():
        shutil.rmtree(docs)
    docs.mkdir(parents=True, exist_ok=True)
    count = 0
    for p in sorted(doc_src.glob("LineageFS-*.md")):
        shutil.copy2(p, docs / p.name)
        count += 1
    print(f"[sync] synced {count} docs from {doc_src}")


def regenerate_sha256sums(rel: Path) -> None:
    lines = []
    for p in sorted(rel.rglob("*")):
        if not p.is_file():
            continue
        if p.name == "SHA256SUMS.txt" or p.name.endswith(("-shm", "-wal")):
            continue
        digest = hashlib.sha256(p.read_bytes()).hexdigest()
        lines.append(f"{digest}  {p.relative_to(rel).as_posix()}")
    (rel / "SHA256SUMS.txt").write_bytes(("\n".join(lines) + "\n").encode("utf-8"))
    print(f"[sync] wrote SHA256SUMS.txt with {len(lines)} entries")


def stop_demo_listener(port: int = 47820) -> None:
    if os.name != "nt":
        raise SystemExit("demo daemon restart currently supports Windows only")
    script = (
        f"$conn = Get-NetTCPConnection -LocalPort {port} -State Listen -ErrorAction SilentlyContinue | Select-Object -First 1\n"
        "if ($conn) {\n"
        "  $p = Get-Process -Id $conn.OwningProcess -ErrorAction SilentlyContinue\n"
        "  if ($p -and $p.ProcessName -like 'lineagefs-daemon*') {\n"
        "    Stop-Process -Id $p.Id -Force\n"
        "    Write-Output \"stopped:$($p.Id)\"\n"
        "  } else {\n"
        "    Write-Output \"foreign:$($p.ProcessName)\"\n"
        "  }\n"
        "} else { Write-Output 'none' }"
    )
    proc = subprocess.run(
        ["powershell", "-NoProfile", "-Command", script],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    out = (proc.stdout or "").strip()
    if out.startswith("foreign:"):
        raise SystemExit(f"port {port} is held by a non-LineageFS process ({out.split(':', 1)[1]}); not restarting demo")
    if out.startswith("stopped:"):
        print(f"[sync] stopped previous demo daemon pid {out.split(':', 1)[1]}")
        for _ in range(20):
            try:
                urllib.request.urlopen(f"http://127.0.0.1:{port}/api/health", timeout=1).close()
                time.sleep(0.25)
            except Exception:
                break


def restart_demo(rel: Path, version: str, port: int = 47820) -> dict:
    stop_demo_listener(port)
    daemon = rel / "lineagefs-daemon.exe"
    roots_config = rel / "demo-roots.json"
    roots_config.write_text(
        json.dumps({"roots": ["demo_data"]}, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    log_path = Path(tempfile.gettempdir()) / "lineagefs-demo-daemon.log"
    log_file = open(log_path, "ab")
    cmd = [
        str(daemon),
        "serve",
        "--roots-config",
        "demo-roots.json",
        "--db",
        "demo.db",
        "--bind",
        f"127.0.0.1:{port}",
        "--web-dist",
        "lighttable-web-dist",
        "--no-diff",
    ]
    flags = 0
    if os.name == "nt":
        flags = getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0) | getattr(subprocess, "DETACHED_PROCESS", 0)
    subprocess.Popen(cmd, cwd=str(rel), stdin=subprocess.DEVNULL, stdout=log_file, stderr=subprocess.STDOUT, creationflags=flags)
    last_error = ""
    for _ in range(80):
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/health", timeout=1) as resp:
                health = json.loads(resp.read().decode("utf-8"))
                if health.get("status") == "ok":
                    if health.get("version") != version:
                        raise SystemExit(
                            f"demo daemon reports version {health.get('version')!r}, expected {version!r}"
                        )
                    return health
        except SystemExit:
            raise
        except Exception as exc:
            last_error = str(exc)
        time.sleep(0.5)
    raise SystemExit(f"demo daemon did not become healthy on 127.0.0.1:{port}: {last_error} (log: {log_path})")


def main() -> int:
    parser = argparse.ArgumentParser(description="Sync a published LineageFS release into the local release folder")
    parser.add_argument("--version", default="")
    parser.add_argument("--assets-dir", default="")
    parser.add_argument("--repo", default="")
    parser.add_argument("--keep-download", action="store_true")
    parser.add_argument("--no-restart", action="store_true", help="skip restarting the local 47820 demo daemon")
    args = parser.parse_args()

    version = args.version or read_workspace_version(PROJ)
    rel = Path(os.environ.get("LINEAGEFS_RELEASE_DIR", PROJ.parent / "release")).resolve()
    rel.mkdir(parents=True, exist_ok=True)

    temp_download: Path | None = None
    if args.assets_dir:
        assets_dir = Path(args.assets_dir).resolve()
        if not assets_dir.is_dir():
            raise SystemExit(f"assets dir not found: {assets_dir}")
    else:
        repo = repo_slug(PROJ, args.repo)
        temp_download = Path(tempfile.mkdtemp(prefix=f"lineagefs-v{version}-assets-"))
        assets_dir = temp_download
        print(f"[sync] downloading v{version} assets from {repo} into {assets_dir}")
        download_assets(repo, version, assets_dir)

    try:
        for name in required_assets(version):
            if not (assets_dir / name).is_file():
                raise SystemExit(f"required asset missing from downloaded release: {name}")
        verify_upstream_assets(assets_dir, version)
        if not args.no_restart:
            stop_demo_listener(47820)

        current_installers = {f"LineageFS_{version}_x64-setup.exe", f"LineageFS_{version}_x64_en-US.msi"}
        for pattern in ("LineageFS_*_x64-setup.exe", "LineageFS_*_x64_en-US.msi"):
            for old in rel.glob(pattern):
                if old.name not in current_installers:
                    old.unlink()
                    print(f"[sync] removed stale installer {old.name}")

        for path in sorted(assets_dir.iterdir()):
            if not path.is_file() or path.name == "SHA256SUMS.txt":
                continue
            dst = rel / path.name
            if dst.exists():
                dst.unlink()
            shutil.copy2(path, dst)
            print(f"[sync] copied {path.name}")

        web_tmp = Path(tempfile.mkdtemp(prefix="lineagefs-web-dist-"))
        try:
            safe_extract_zip(assets_dir / "lighttable-web-dist.zip", web_tmp, preserve_mtime=False)
            dist_src = web_tmp / "dist"
            if not dist_src.is_dir():
                raise SystemExit("lighttable-web-dist.zip did not contain dist/")
            dist_dst = rel / "lighttable-web-dist"
            if dist_dst.exists():
                shutil.rmtree(dist_dst)
            shutil.move(str(dist_src), str(dist_dst))
            print("[sync] synced lighttable-web-dist")
        finally:
            shutil.rmtree(web_tmp, ignore_errors=True)

        demo_dst = rel / "demo_data"
        if demo_dst.exists():
            shutil.rmtree(demo_dst)
        safe_extract_zip(assets_dir / "demo_data.zip", rel, preserve_mtime=True)
        if not demo_dst.is_dir():
            raise SystemExit("demo_data.zip did not contain demo_data/")
        demo_files = sum(1 for p in demo_dst.rglob("*") if p.is_file())
        print(f"[sync] synced demo_data files: {demo_files}")

        for old in rel.glob("demo.db*"):
            old.unlink()
        demo_roots = rel / "demo-roots.json"
        if demo_roots.exists():
            demo_roots.unlink()
        daemon = rel / "lineagefs-daemon.exe"
        if not daemon.is_file():
            raise SystemExit("lineagefs-daemon.exe missing after copy")
        proc = subprocess.run(
            [str(daemon), "scan", "--root", "demo_data", "--db", "demo.db", "--json"],
            cwd=str(rel),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if proc.returncode != 0:
            print(proc.stdout[-800:])
            print(proc.stderr[-800:], file=sys.stderr)
            raise SystemExit("release daemon scan failed")
        print("[sync] scanned demo.db:", (proc.stdout or "").strip()[-260:])

        sync_docs(rel, PROJ)
        regenerate_sha256sums(rel)

        issues, notes = validate(rel, version, PROJ, check_meta=True, run_binary=True, check_db=True)
        for note in notes:
            print(f"[validate] {note}")
        if issues:
            print(f"[sync] validation FAILED with {len(issues)} issue(s):", file=sys.stderr)
            for issue in issues:
                print(f"  - {issue}", file=sys.stderr)
            return 1
        print(f"[sync] OK: release {rel} synced and validated for v{version}")
        if not args.no_restart:
            health = restart_demo(rel, version)
            print(
                f"[sync] demo daemon v{health.get('version')} healthy on http://127.0.0.1:47820/ "
                f"({health.get('files')} files / {health.get('islands')} islands / {health.get('stacks')} stacks / {health.get('edges')} edges)"
            )
        return 0
    finally:
        if temp_download is not None and not args.keep_download:
            shutil.rmtree(temp_download, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
