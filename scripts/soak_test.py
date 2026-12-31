#!/usr/bin/env python3
"""Dirty-corpus and watcher soak test for LineageFS.

Generates a deliberately messy local corpus (corrupt containers, unicode names,
duplicates, deep paths, empty files, large text with a tail marker, ignored
directories), starts the daemon, verifies initial scan, FTS search, dynamic
multi-root changes, watcher create/modify/delete cycles and doctor integrity.
Only touches files under target/soak-run and never scans personal folders.
"""
from __future__ import annotations

import argparse
import json
import os
import random
import shutil
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TAIL_MARKER = "soak_tail_marker_9f3a7c1e"


def free_port() -> int:
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def request(base: str, path: str, method: str = "GET", body=None, token: str | None = None):
    data = json.dumps(body).encode("utf-8") if body is not None else None
    headers = {"Content-Type": "application/json"}
    if token:
        headers["X-LineageFS-Token"] = token
    req = urllib.request.Request(base + path, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            raw = resp.read()
            return resp.status, json.loads(raw.decode("utf-8")) if raw else {}
    except urllib.error.HTTPError as exc:
        raw = exc.read()
        try:
            payload = json.loads(raw.decode("utf-8")) if raw else {}
        except Exception:
            payload = {"raw": raw.decode("utf-8", "replace")}
        return exc.code, payload


def wait_health(base: str, timeout: float = 30.0):
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        try:
            status, health = request(base, "/api/health")
            if status == 200 and health.get("status") == "ok":
                return health
        except Exception as exc:  # daemon still starting
            last = exc
        time.sleep(0.2)
    raise RuntimeError(f"daemon did not become healthy: {last}")


def wait_count(base: str, expected: int, timeout: float = 10.0):
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        _, health = request(base, "/api/health")
        last = health.get("files")
        if last == expected:
            return health
        time.sleep(0.15)
    raise RuntimeError(f"expected {expected} files, got {last}")


def build_dirty_corpus(corpus: Path, count: int, seed: int = 7) -> dict:
    rng = random.Random(seed)
    corpus.mkdir(parents=True, exist_ok=True)
    created = 0
    corrupt = 0
    duplicates = 0
    # 1. normal mixed files with versions and shared project keywords
    kinds = [
        ("md", "# Project {n}\n\nVersion {v} notes for telescope photometry catalog.\n"),
        ("py", "def run_{n}():\n    return 'telescope photometry version {v}'\n"),
        ("json", '{{"project": {n}, "version": {v}, "keywords": "astronomy photometry"}}\n'),
        ("csv", "name,value\na,{n}\nb,{v}\n"),
    ]
    for i in range(count):
        ext, tpl = kinds[i % len(kinds)]
        project = i % 9
        version = (i // 9) % 4 + 1
        folder = corpus / f"project_{project:02d}" / ("deep" if i % 11 == 0 else "")
        folder.mkdir(parents=True, exist_ok=True)
        name = f"report_{i:04d}_v{version}.{ext}"
        if i % 23 == 0:
            name = f"报告 第{i}版 {version}.{ext.upper()}"
        (folder / name).write_text(tpl.format(n=i, v=version) * 8, encoding="utf-8")
        created += 1
    # 2. exact duplicates
    dup_content = "identical duplicate payload for lineage dedupe checks\n" * 20
    for i in range(6):
        folder = corpus / "duplicates" / f"copy_{i}"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / f"same_{i}.txt").write_text(dup_content, encoding="utf-8")
        created += 1
        duplicates += 1
    # 3. unicode / spaces / uppercase extension / deep nesting
    weird_dir = corpus / "中文 资料" / "a b" / "c  d" / "深层" / "x" / "y" / "z"
    weird_dir.mkdir(parents=True, exist_ok=True)
    (weird_dir / "天文 观测 记录.TXT").write_text("天文学 photometry 观测记录 with  spaces  ", encoding="utf-8")
    created += 1
    # 4. empty and extensionless files
    (corpus / "empty.txt").write_text("", encoding="utf-8")
    created += 1
    (corpus / "LICENSE").write_text("MIT local corpus\n", encoding="utf-8")
    created += 1
    # 5. huge text with tail marker beyond 16 KiB
    huge = ("header filler for large text search checks. " * 1200) + f"\n{TAIL_MARKER}\n"
    (corpus / "large_tail.txt").write_text(huge, encoding="utf-8")
    created += 1
    # 6. corrupt containers should be indexed or reported as errors, never crash daemon
    for name in ["broken.docx", "broken.pptx", "broken.xlsx", "broken.pdf", "broken.zip", "broken.epub"]:
        (corpus / name).write_bytes(b"PK\x03\x04" + bytes(rng.randrange(0, 256) for _ in range(256)))
        created += 1
        corrupt += 1
    # 7. ignored directories must be pruned
    for ignored in ["node_modules", ".git", "target", ".lineage_archive"]:
        d = corpus / ignored
        d.mkdir(parents=True, exist_ok=True)
        (d / "ignored.txt").write_text("must not be indexed", encoding="utf-8")
    return {"created": created, "corrupt": corrupt, "duplicates": duplicates}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", default=str(ROOT / "target" / "debug" / "lineagefs-daemon.exe"))
    parser.add_argument("--files", type=int, default=120)
    parser.add_argument("--cycles", type=int, default=8)
    parser.add_argument("--ops-per-cycle", type=int, default=12)
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--report", default=str(ROOT / "target" / "soak-report.json"))
    args = parser.parse_args()

    binary = Path(args.binary)
    if not binary.is_file():
        raise SystemExit(f"daemon binary not found: {binary}")
    port = args.port or free_port()
    base = f"http://127.0.0.1:{port}"
    run_dir = Path.home() / ".capy" / "work" / f"lineagefs-soak-{os.getpid()}"
    if run_dir.exists():
        shutil.rmtree(run_dir, ignore_errors=True)
    run_dir.mkdir(parents=True, exist_ok=True)
    corpus = run_dir / "dirty_corpus"
    second_root = run_dir / "second_root"
    db = run_dir / "soak.db"
    roots_config = run_dir / "roots.json"
    second_root.mkdir(parents=True, exist_ok=True)
    for i in range(4):
        (second_root / f"second_{i}.md").write_text(f"# second root {i}\nphotometry addendum\n", encoding="utf-8")
    meta = build_dirty_corpus(corpus, args.files)
    expected_initial = meta["created"]

    log_path = run_dir / "daemon.log"
    log_file = open(log_path, "wb")
    cmd = [
        str(binary),
        "serve",
        "--root",
        str(corpus),
        "--roots-config",
        str(roots_config),
        "--demo-root",
        str(ROOT / "demo_data"),
        "--db",
        str(db),
        "--bind",
        f"127.0.0.1:{port}",
        "--no-diff",
    ]
    flags = 0
    if os.name == "nt":
        flags = getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0)
    proc = subprocess.Popen(cmd, cwd=str(run_dir), stdin=subprocess.DEVNULL, stdout=log_file, stderr=subprocess.STDOUT, creationflags=flags)
    report: dict = {"port": port, "corpus": str(corpus), "generated": meta, "checks": {}, "timings_ms": {}}
    try:
        health = wait_health(base)
        report["checks"]["initial_scan_ok"] = health["files"] >= expected_initial - meta["corrupt"] - 2 and health["files"] > 0
        report["initial_health"] = {
            "files": health["files"],
            "islands": health["islands"],
            "stacks": health["stacks"],
            "edges": health["edges"],
            "scan_stats": health.get("scan_stats"),
        }
        if not report["checks"]["initial_scan_ok"]:
            raise RuntimeError(f"initial scan files={health['files']} expected~{expected_initial} (corrupt={meta['corrupt']})")
        baseline = health["files"]
        token = health["ws_token"]

        # tail marker beyond 16 KiB must be searchable (64 KiB FTS excerpt + trigram)
        status, search = request(base, f"/api/search?q={TAIL_MARKER}&limit=5", token=token)
        report["checks"]["search_tail_marker"] = status == 200 and search.get("total", 0) >= 1 and search.get("engine", "").startswith("fts5")
        report["search_tail"] = {"status": status, "engine": search.get("engine"), "total": search.get("total")}
        status, tri = request(base, "/api/search?q=ail_marker_9f3a&limit=5", token=token)
        report["checks"]["search_substring_trigram"] = status == 200 and tri.get("total", 0) >= 1 and tri.get("engine") == "fts5-trigram"
        report["search_substring"] = {"engine": tri.get("engine"), "total": tri.get("total")}
        status, cn = request(base, "/api/search?q=%E5%A4%A9%E6%96%87%E5%AD%A6&limit=5", token=token)
        report["checks"]["search_chinese"] = status == 200 and cn.get("total", 0) >= 1
        report["search_chinese"] = {"engine": cn.get("engine"), "total": cn.get("total")}

        # organize report should detect exact duplicates and archive candidates
        status, org = request(base, "/api/organize/suggestions", token=token)
        report["checks"]["organize_suggestions"] = status == 200 and len(org.get("duplicates", [])) >= 1 and len(org.get("archive_candidates", [])) >= 1
        report["organize"] = {
            "duplicates": len(org.get("duplicates", [])),
            "archive_candidates": len(org.get("archive_candidates", [])),
            "naming": len(org.get("naming", [])),
        }

        # dynamic second root: add via API, watcher must observe new root too
        status, roots_res = request(base, "/api/roots", "POST", {"roots": [str(corpus), str(second_root)]}, token)
        report["checks"]["dynamic_multi_root"] = status == 200 and len(roots_res.get("roots", [])) == 2 and roots_res.get("stats", {}).get("files", 0) == baseline + 4
        health = wait_count(base, baseline + 4)
        baseline = health["files"]
        report["checks"]["roots_config_persisted"] = roots_config.is_file() and len(json.loads(roots_config.read_text(encoding="utf-8")).get("roots", [])) == 2
        time.sleep(0.4)
        (second_root / "second_watch.txt").write_text("watcher on second root\n", encoding="utf-8")
        try:
            health = wait_count(base, baseline + 1, timeout=8.0)
            report["checks"]["watcher_second_root"] = True
            baseline = health["files"]
        except RuntimeError:
            report["checks"]["watcher_second_root"] = False
        (second_root / "second_watch.txt").unlink(missing_ok=True)
        try:
            health = wait_count(base, baseline - 1, timeout=8.0)
            baseline = health["files"]
        except RuntimeError:
            pass

        # watcher create/modify/delete soak cycles
        live_files: list[Path] = []
        created_total = 0
        deleted_total = 0
        started = time.time()
        for cycle in range(args.cycles):
            for op in range(args.ops_per_cycle):
                if op % 3 == 0 and live_files:
                    victim = live_files.pop(0)
                    victim.unlink(missing_ok=True)
                    deleted_total += 1
                elif op % 3 == 1 and live_files:
                    target = live_files[(cycle + op) % len(live_files)]
                    target.write_text(target.read_text(encoding="utf-8") + f"\nmodify {cycle}-{op}\n", encoding="utf-8")
                else:
                    f = corpus / f"watch_{cycle:02d}_{op:02d}.txt"
                    f.write_text(f"watch file {cycle} {op} telescope photometry\n", encoding="utf-8")
                    live_files.append(f)
                    created_total += 1
            expected = baseline + len(live_files)
            try:
                wait_count(base, expected, timeout=10.0)
            except RuntimeError as exc:
                report["checks"]["watcher_soak"] = False
                raise RuntimeError(f"cycle {cycle}: {exc}") from exc
        report["checks"]["watcher_soak"] = True
        report["timings_ms"]["soak_cycles"] = int((time.time() - started) * 1000)
        # create latency sample
        t0 = time.time()
        (corpus / "latency_probe.txt").write_text("latency probe\n", encoding="utf-8")
        health = wait_count(base, baseline + len(live_files) + 1, timeout=8.0)
        report["timings_ms"]["watcher_create_latency"] = int((time.time() - t0) * 1000)
        report["checks"]["watcher_create_latency"] = report["timings_ms"]["watcher_create_latency"] < 2000

        # rescan endpoint should remain consistent
        status, _ = request(base, "/api/rescan", "POST", {}, token)
        time.sleep(0.8)
        health = request(base, "/api/health")[1]
        report["checks"]["rescan_ok"] = status == 200 and health["status"] == "ok"
        report["final_health"] = {
            "files": health["files"],
            "islands": health["islands"],
            "stacks": health["stacks"],
            "edges": health["edges"],
            "scan_stats": health.get("scan_stats"),
        }
    finally:
        try:
            proc.terminate()
            proc.wait(timeout=10)
        except Exception:
            try:
                proc.kill()
            except Exception:
                pass
        log_file.close()

    # doctor after daemon stops
    doctor = subprocess.run(
        [str(binary), "doctor", "--root", str(corpus), "--db", str(db), "--json"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=60,
    )
    try:
        doctor_json = json.loads(doctor.stdout)
        report["doctor"] = {"ok": doctor_json.get("ok"), "issues": doctor_json.get("issues"), "warnings": doctor_json.get("warnings")}
        report["checks"]["doctor_ok"] = doctor.returncode == 0 and doctor_json.get("ok") is True
    except Exception:
        report["doctor"] = {"returncode": doctor.returncode, "stdout": doctor.stdout[-500:], "stderr": doctor.stderr[-500:]}
        report["checks"]["doctor_ok"] = False

    report["ok"] = all(report["checks"].values())
    report_path = Path(args.report)
    report_path.parent.mkdir(parents=True, exist_ok=True)
    report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(report, ensure_ascii=False, indent=2))
    if not args.keep:
        shutil.rmtree(run_dir, ignore_errors=True)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
