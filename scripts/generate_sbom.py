#!/usr/bin/env python3
"""Generate a deterministic CycloneDX 1.5 SBOM from Cargo.lock and package-lock.json."""
from __future__ import annotations

import argparse
import datetime as dt
import json
import re
from pathlib import Path

PROJ = Path(__file__).resolve().parent.parent


def workspace_version() -> str:
    text = (PROJ / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'\[workspace\.package\](.*?)(?:\n\[|\Z)', text, re.S)
    if not match:
        return "0.0.0"
    v = re.search(r'^version\s*=\s*"([^"]+)"', match.group(1), re.M)
    return v.group(1) if v else "0.0.0"


def cargo_components() -> list[dict]:
    lock = PROJ / "Cargo.lock"
    if not lock.is_file():
        return []
    text = lock.read_text(encoding="utf-8")
    out = []
    for block in re.split(r"(?m)^\[\[package\]\]\s*$", text)[1:]:
        name = re.search(r'^name\s*=\s*"([^"]+)"', block, re.M)
        version = re.search(r'^version\s*=\s*"([^"]+)"', block, re.M)
        if not name or not version:
            continue
        out.append({
            "type": "library",
            "name": name.group(1),
            "version": version.group(1),
            "purl": f"pkg:cargo/{name.group(1)}@{version.group(1)}",
            "bom-ref": f"cargo:{name.group(1)}@{version.group(1)}",
        })
    return out


def npm_components() -> list[dict]:
    lock = PROJ / "packages" / "lighttable-web" / "package-lock.json"
    if not lock.is_file():
        return []
    data = json.loads(lock.read_text(encoding="utf-8"))
    out = []
    for path, meta in (data.get("packages") or {}).items():
        if not path or not isinstance(meta, dict):
            continue
        name = meta.get("name") or path.split("node_modules/")[-1]
        version = meta.get("version")
        if not name or not version:
            continue
        out.append({
            "type": "library",
            "name": name,
            "version": version,
            "purl": f"pkg:npm/{name}@{version}",
            "bom-ref": f"npm:{name}@{version}",
        })
    return out


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", default=str(PROJ / "sbom.cdx.json"))
    parser.add_argument("--timestamp", default="")
    args = parser.parse_args()
    version = workspace_version()
    timestamp = args.timestamp or dt.datetime.now(dt.timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")
    components = cargo_components() + npm_components()
    dedup = {}
    for c in components:
        dedup[c["purl"]] = c
    components = [dedup[k] for k in sorted(dedup)]
    doc = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": f"urn:uuid:lineagefs-{version}-sbom",
        "version": 1,
        "metadata": {
            "timestamp": timestamp,
            "tools": {
                "components": [{
                    "type": "application",
                    "name": "lineagefs-sbom-generator",
                    "version": version,
                }]
            },
            "component": {
                "type": "application",
                "name": "LineageFS",
                "version": version,
                "purl": f"pkg:generic/lineagefs@{version}",
            },
        },
        "components": components,
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {out} with {len(components)} components for v{version}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
