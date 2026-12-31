#!/usr/bin/env python3
"""Validate LineageFS release artifacts before publishing or local sync.

Checks:
  * version alignment across Cargo workspace, Tauri, npm package/lock, docs
  * required release asset names for the expected version
  * SHA256SUMS.txt completeness and every digest
  * `lineagefs-daemon.exe --version` (when runnable)
  * local/developer path leaks in binaries and archives
  * optional `lineagefs-daemon.exe doctor` against the bundled demo DB
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import zipfile
from pathlib import Path

try:
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")
except Exception:
    pass

PROJ = Path(__file__).resolve().parents[1]


def read_workspace_version(proj: Path) -> str:
    text = (proj / "Cargo.toml").read_text(encoding="utf-8")
    section = re.search(r"\[workspace\.package\](.*?)(?:\n\[|\Z)", text, re.S)
    if not section:
        raise SystemExit("Cargo.toml is missing [workspace.package]")
    match = re.search(r'^version\s*=\s*"([^"]+)"', section.group(1), re.M)
    if not match:
        raise SystemExit("Cargo.toml [workspace.package] is missing version")
    return match.group(1)


def parse_sha256sums(path: Path) -> tuple[dict[str, str], list[str]]:
    entries: dict[str, str] = {}
    issues: list[str] = []
    if not path.exists():
        return entries, [f"missing {path.name}"]
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not raw.strip():
            continue
        match = re.match(r"^([0-9a-fA-F]{64})  (.+)$", raw)
        if not match:
            issues.append(f"SHA256SUMS.txt:{lineno} malformed line")
            continue
        digest, rel = match.group(1).lower(), match.group(2)
        if rel.startswith("/") or rel.startswith("\\") or ".." in Path(rel).parts:
            issues.append(f"SHA256SUMS.txt:{lineno} unsafe path {rel}")
            continue
        if rel in entries:
            issues.append(f"SHA256SUMS.txt:{lineno} duplicate entry {rel}")
            continue
        entries[rel] = digest
    return entries, issues


def check_version_alignment(proj: Path, version: str) -> list[str]:
    issues: list[str] = []

    def check(label: str, actual: str) -> None:
        if actual != version:
            issues.append(f"version mismatch: {label} is {actual!r}, expected {version!r}")

    try:
        tauri = json.loads((proj / "packages/shell-desktop/src-tauri/tauri.conf.json").read_text(encoding="utf-8"))
        check("tauri.conf.json version", str(tauri.get("version", "")))
    except Exception as exc:
        issues.append(f"cannot read tauri.conf.json: {exc}")
    try:
        pkg = json.loads((proj / "packages/lighttable-web/package.json").read_text(encoding="utf-8"))
        check("package.json version", str(pkg.get("version", "")))
    except Exception as exc:
        issues.append(f"cannot read package.json: {exc}")
    try:
        lock = json.loads((proj / "packages/lighttable-web/package-lock.json").read_text(encoding="utf-8"))
        check("package-lock.json version", str(lock.get("version", "")))
        check("package-lock.json packages[''] version", str(lock.get("packages", {}).get("", {}).get("version", "")))
    except Exception as exc:
        issues.append(f"cannot read package-lock.json: {exc}")
    try:
        tauri_cargo = (proj / "packages/shell-desktop/src-tauri/Cargo.toml").read_text(encoding="utf-8")
        match = re.search(r'^version\s*=\s*"([^"]+)"', tauri_cargo, re.M)
        check("src-tauri/Cargo.toml version", match.group(1) if match else "")
    except Exception as exc:
        issues.append(f"cannot read src-tauri/Cargo.toml: {exc}")

    for label, path, needle in [
        ("README.md", proj / "README.md", f"v{version}"),
        ("scripts/release_README.txt", proj / "scripts/release_README.txt", f"v{version}"),
        ("CHANGELOG.md", proj / "CHANGELOG.md", f"v{version}"),
    ]:
        if not path.exists():
            issues.append(f"missing {label}")
            continue
        text = path.read_text(encoding="utf-8")
        if needle not in text:
            issues.append(f"{label} does not mention {needle}")
    rel_readme = proj / "scripts/release_README.txt"
    if rel_readme.exists():
        text = rel_readme.read_text(encoding="utf-8")
        for asset in (f"LineageFS_{version}_x64-setup.exe", f"LineageFS_{version}_x64_en-US.msi"):
            if asset not in text:
                issues.append(f"scripts/release_README.txt does not mention {asset}")
    return issues


def required_assets(version: str) -> list[str]:
    return [
        "lineagefs-daemon.exe",
        "lineagefs-desktop.exe",
        f"LineageFS_{version}_x64-setup.exe",
        f"LineageFS_{version}_x64_en-US.msi",
        "LineageFS-portable-win64.zip",
        "lighttable-web-dist.zip",
        "demo_data.zip",
        "demo.db",
        "SHA256SUMS.txt",
        "README.txt",
        "LICENSE",
        "CHANGELOG.md",
        "sbom.cdx.json",
        "lineagefs-daemon-linux-x64.tar.gz",
        "lineagefs-daemon-macos-x64.tar.gz",
    ]


def _allowed_dependency_path(path: str) -> bool:
    low = path.replace("/", "\\").lower()
    for marker in ("\\.cargo\\", "\\.rustup\\"):
        idx = low.find(marker)
        if idx >= 0:
            return True
    return False


def scan_local_paths(data: bytes, label: str, proj: Path) -> list[str]:
    findings: list[str] = []

    def add(path: str) -> None:
        if _allowed_dependency_path(path):
            return
        item = f"{label}: {path[:180]}"
        if item not in findings:
            findings.append(item)

    text = data.decode("latin-1", errors="ignore")
    for match in re.finditer(r"(?i)[A-Za-z]:\\Users\\([^\\\x00\r\n\"']+)((?:\\[^\x00\r\n\"']*)?)", text):
        add(match.group(0))
    for match in re.finditer(r"/(?:Users|home)/([^/\x00\r\n\"']+)((?:/[^\x00\r\n\"']*)?)", text):
        add(match.group(0))

    utf16 = data.decode("utf-16le", errors="ignore")
    for match in re.finditer(r"(?i)[A-Za-z]:\\Users\\([^\\\x00\r\n\"']+)((?:\\[^\x00\r\n\"']*)?)", utf16):
        add(match.group(0))
    for match in re.finditer(r"/(?:Users|home)/([^/\x00\r\n\"']+)((?:/[^\x00\r\n\"']*)?)", utf16):
        add(match.group(0))

    markers = {
        "Desktop\\LineageFS",
        "Desktop/LineageFS",
        "LineageFS  工作区",
    }
    for base in (proj, proj.parent):
        for candidate in (str(base), str(base).replace("\\", "/"), str(base).replace("/", "\\")):
            markers.add(candidate)
    for marker in sorted(markers):
        if len(marker) < 8:
            continue
        if marker.encode("utf-8") in data:
            findings.append(f"{label}: workspace path marker {marker!r}")
        if marker.encode("utf-16le") in data:
            findings.append(f"{label}: workspace path marker (UTF-16) {marker!r}")
    return findings


def scan_release_binaries(rel: Path, proj: Path) -> tuple[list[str], int]:
    findings: list[str] = []
    scanned = 0
    for path in sorted(rel.rglob("*")):
        if not path.is_file():
            continue
        suffix = path.suffix.lower()
        label = path.relative_to(rel).as_posix()
        if suffix in (".exe", ".msi", ".dll"):
            scanned += 1
            findings.extend(scan_local_paths(path.read_bytes(), label, proj))
        elif suffix == ".zip":
            try:
                with zipfile.ZipFile(path) as zf:
                    for info in zf.infolist():
                        if info.is_dir() or not info.filename.lower().endswith((".exe", ".msi", ".dll")):
                            continue
                        scanned += 1
                        findings.extend(scan_local_paths(zf.read(info), f"{label}!{info.filename}", proj))
            except Exception as exc:
                findings.append(f"{label}: cannot read zip for path scan: {exc}")
    deduped = list(dict.fromkeys(findings))
    return deduped, scanned


def check_archives(rel: Path) -> list[str]:
    issues: list[str] = []

    def digest(path: Path) -> str:
        return hashlib.sha256(path.read_bytes()).hexdigest()

    portable = rel / "LineageFS-portable-win64.zip"
    if portable.is_file():
        try:
            with zipfile.ZipFile(portable) as zf:
                names = set(zf.namelist())
                for inner, top in [
                    ("LineageFS/lineagefs-daemon.exe", "lineagefs-daemon.exe"),
                    ("LineageFS/lineagefs-desktop.exe", "lineagefs-desktop.exe"),
                    ("LineageFS/README.txt", "README.txt"),
                ]:
                    if inner not in names:
                        issues.append(f"portable zip missing {inner}")
                    elif (rel / top).is_file():
                        if hashlib.sha256(zf.read(inner)).hexdigest() != digest(rel / top):
                            issues.append(f"portable zip {inner} differs from top-level {top}")
                if "LineageFS/packages/lighttable-web/dist/index.html" not in names:
                    issues.append("portable zip missing lighttable-web dist index.html")
                if not any(name.startswith("LineageFS/demo_data/") and not name.endswith("/") for name in names):
                    issues.append("portable zip missing demo_data files")
        except Exception as exc:
            issues.append(f"cannot inspect portable zip: {exc}")

    web_zip = rel / "lighttable-web-dist.zip"
    if web_zip.is_file():
        try:
            with zipfile.ZipFile(web_zip) as zf:
                if "dist/index.html" not in set(zf.namelist()):
                    issues.append("lighttable-web-dist.zip missing dist/index.html")
        except Exception as exc:
            issues.append(f"cannot inspect lighttable-web-dist.zip: {exc}")

    demo_zip = rel / "demo_data.zip"
    if demo_zip.is_file():
        try:
            with zipfile.ZipFile(demo_zip) as zf:
                if not any(n.startswith("demo_data/") and not n.endswith("/") for n in zf.namelist()):
                    issues.append("demo_data.zip missing demo_data files")
        except Exception as exc:
            issues.append(f"cannot inspect demo_data.zip: {exc}")
    return issues


def validate(
    rel: Path,
    version: str,
    proj: Path = PROJ,
    *,
    check_meta: bool = True,
    run_binary: bool = True,
    check_db: bool = True,
) -> tuple[list[str], list[str]]:
    issues: list[str] = []
    notes: list[str] = []
    if not rel.is_dir():
        return [f"release directory not found: {rel}"], notes

    if check_meta:
        issues.extend(check_version_alignment(proj, version))

    for name in required_assets(version):
        if not (rel / name).is_file():
            issues.append(f"missing required release asset: {name}")

    sbom_path = rel / "sbom.cdx.json"
    if sbom_path.is_file():
        try:
            sbom = json.loads(sbom_path.read_text(encoding="utf-8"))
            if sbom.get("bomFormat") != "CycloneDX" or sbom.get("specVersion") != "1.5":
                issues.append("sbom.cdx.json: unexpected bomFormat/specVersion")
            if not sbom.get("components"):
                issues.append("sbom.cdx.json: components is empty")
            meta_ver = ((sbom.get("metadata") or {}).get("component") or {}).get("version")
            if meta_ver != version:
                issues.append(f"sbom.cdx.json: metadata component version {meta_ver!r} != {version!r}")
            else:
                notes.append(f"sbom.cdx.json: CycloneDX 1.5, {len(sbom.get('components', []))} components")
        except Exception as exc:
            issues.append(f"sbom.cdx.json invalid: {exc}")

    sums_path = rel / "SHA256SUMS.txt"
    entries, sum_issues = parse_sha256sums(sums_path)
    issues.extend(sum_issues)
    for rel_path, digest in entries.items():
        target = rel / rel_path
        if not target.is_file():
            issues.append(f"SHA256SUMS entry missing on disk: {rel_path}")
            continue
        actual = hashlib.sha256(target.read_bytes()).hexdigest()
        if actual != digest:
            issues.append(f"SHA256 mismatch: {rel_path}")
    if entries:
        for path in sorted(rel.rglob("*")):
            if not path.is_file():
                continue
            if path.name == "SHA256SUMS.txt" or path.name.endswith(("-shm", "-wal")):
                continue
            rel_path = path.relative_to(rel).as_posix()
            if rel_path not in entries:
                issues.append(f"file not covered by SHA256SUMS.txt: {rel_path}")

    daemon = rel / "lineagefs-daemon.exe"
    if run_binary and daemon.is_file() and (os.name == "nt" or daemon.suffix.lower() != ".exe"):
        try:
            proc = subprocess.run(
                [str(daemon), "--version"],
                cwd=str(rel),
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=30,
            )
            actual = (proc.stdout or "").strip()
            expected = f"lineagefs-daemon {version}"
            if proc.returncode != 0:
                issues.append(f"daemon --version exited {proc.returncode}")
            elif actual != expected:
                issues.append(f"daemon --version is {actual!r}, expected {expected!r}")
            else:
                notes.append(f"daemon --version: {actual}")
        except Exception as exc:
            issues.append(f"failed to run daemon --version: {exc}")

    if check_db and daemon.is_file() and (rel / "demo.db").is_file() and (rel / "demo_data").is_dir():
        if os.name == "nt" or daemon.suffix.lower() != ".exe":
            try:
                proc = subprocess.run(
                    [str(daemon), "doctor", "--root", "demo_data", "--db", "demo.db", "--json"],
                    cwd=str(rel),
                    capture_output=True,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    timeout=60,
                )
                if proc.returncode != 0:
                    issues.append(f"daemon doctor failed: {(proc.stderr or proc.stdout).strip()[:300]}")
                else:
                    notes.append("daemon doctor: OK")
            except Exception as exc:
                issues.append(f"failed to run daemon doctor: {exc}")

    issues.extend(check_archives(rel))

    path_findings, scanned = scan_release_binaries(rel, proj)
    issues.extend(f"local path leak: {item}" for item in path_findings)
    notes.append(f"binary path scan: {scanned} binaries/entries checked, {len(path_findings)} leak(s)")
    return issues, notes


def main() -> int:
    parser = argparse.ArgumentParser(description="Validate LineageFS release artifacts")
    parser.add_argument("--dir", dest="rel", default=str(PROJ.parent / "release"))
    parser.add_argument("--version", default="")
    parser.add_argument("--print-version", action="store_true")
    parser.add_argument("--skip-meta", action="store_true")
    parser.add_argument("--skip-binary", action="store_true")
    parser.add_argument("--skip-db", action="store_true")
    args = parser.parse_args()

    version = args.version or read_workspace_version(PROJ)
    if args.print_version:
        print(version)
        return 0
    rel = Path(args.rel).resolve()
    issues, notes = validate(
        rel,
        version,
        PROJ,
        check_meta=not args.skip_meta,
        run_binary=not args.skip_binary,
        check_db=not args.skip_db,
    )
    for note in notes:
        print(f"[validate] {note}")
    if issues:
        print(f"[validate] FAILED with {len(issues)} issue(s):", file=sys.stderr)
        for issue in issues:
            print(f"  - {issue}", file=sys.stderr)
        return 1
    print(f"[validate] OK: release {rel} matches version {version}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
