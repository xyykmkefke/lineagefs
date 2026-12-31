use std::process::Command;

fn daemon() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lineagefs-daemon"))
}

#[test]
fn doctor_compact_and_audit_cli() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), b"hello").unwrap();
    std::fs::write(root.join("b.md"), b"world").unwrap();
    let db = dir.path().join("test.db");

    let scan = daemon()
        .args(["scan", "--root"])
        .arg(&root)
        .arg("--db")
        .arg(&db)
        .arg("--json")
        .output()
        .unwrap();
    assert!(scan.status.success(), "{}", String::from_utf8_lossy(&scan.stderr));

    let doctor = daemon()
        .args(["doctor", "--root"])
        .arg(&root)
        .arg("--db")
        .arg(&db)
        .arg("--json")
        .output()
        .unwrap();
    assert!(doctor.status.success(), "{}", String::from_utf8_lossy(&doctor.stderr));
    let report: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(report["db"]["integrity"][0], "ok");
    assert_eq!(report["stats"]["files"], 2);
    assert_eq!(report["archive"]["ok"], true);
    assert_eq!(report["roots"][0]["exists"], true);

    let compact = daemon()
        .args(["compact", "--db"])
        .arg(&db)
        .arg("--json")
        .output()
        .unwrap();
    assert!(compact.status.success(), "{}", String::from_utf8_lossy(&compact.stderr));
    let compact_json: serde_json::Value = serde_json::from_slice(&compact.stdout).unwrap();
    assert!(compact_json["db_bytes_after"].as_u64().unwrap() > 0);

    let audit = daemon().args(["audit", "--db"]).arg(&db).output().unwrap();
    assert!(audit.status.success(), "{}", String::from_utf8_lossy(&audit.stderr));
    let audit_json: serde_json::Value = serde_json::from_slice(&audit.stdout).unwrap();
    assert_eq!(audit_json["ok"], true);
    assert_eq!(audit_json["total_transactions"], 0);
}

#[test]
fn doctor_fails_for_missing_db_and_root() {
    let dir = tempfile::tempdir().unwrap();
    let missing_db = dir.path().join("missing.db");
    let missing_root = dir.path().join("missing-root");
    let out = daemon()
        .args(["doctor", "--root"])
        .arg(&missing_root)
        .arg("--db")
        .arg(&missing_db)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["ok"], false);
    assert!(!report["errors"].as_array().unwrap().is_empty());
    assert!(!missing_db.exists());
}


#[test]
fn doctor_fix_and_archive_backup_cli() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir_all(&root).unwrap();
    let v1 = root.join("report_v1.md");
    let v2 = root.join("report_v2.md");
    std::fs::write(&v1, b"version one").unwrap();
    std::fs::write(&v2, b"version two").unwrap();
    let db = dir.path().join("test.db");
    let scan = daemon()
        .args(["scan", "--root"])
        .arg(&root)
        .arg("--db")
        .arg(&db)
        .arg("--json")
        .output()
        .unwrap();
    assert!(scan.status.success(), "{}", String::from_utf8_lossy(&scan.stderr));
    let archive = daemon()
        .args(["archive", "--db"])
        .arg(&db)
        .args(["--stack", "1"])
        .output()
        .unwrap();
    assert!(archive.status.success(), "{}", String::from_utf8_lossy(&archive.stderr));
    let tx: serde_json::Value = serde_json::from_slice(&archive.stdout).unwrap();
    let archived_path = std::path::PathBuf::from(tx["moves"][0]["archived_path"].as_str().unwrap());
    // Simulate manual restore while the transaction is still committed.
    std::fs::write(&v1, b"version one").unwrap();
    std::fs::remove_file(&archived_path).unwrap();
    let dry = daemon()
        .args(["doctor", "--root"])
        .arg(&root)
        .arg("--db")
        .arg(&db)
        .args(["--fix", "--json"])
        .output()
        .unwrap();
    assert!(dry.status.success(), "{}", String::from_utf8_lossy(&dry.stderr));
    let dry_json: serde_json::Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(dry_json["repair"]["dry_run"], true);
    assert_eq!(dry_json["repair"]["applied"], 0);
    assert_eq!(dry_json["repair"]["actions"][0]["kind"], "mark_restored");
    let apply = daemon()
        .args(["doctor", "--root"])
        .arg(&root)
        .arg("--db")
        .arg(&db)
        .args(["--fix", "--apply", "--json"])
        .output()
        .unwrap();
    assert!(apply.status.success(), "{}", String::from_utf8_lossy(&apply.stderr));
    let apply_json: serde_json::Value = serde_json::from_slice(&apply.stdout).unwrap();
    assert_eq!(apply_json["repair"]["dry_run"], false);
    assert_eq!(apply_json["repair"]["applied"], 1);
    assert_eq!(apply_json["archive"]["ok"], true);

    // Backup import drill: build backup JSON from the original transaction and import into a fresh DB.
    let backup = serde_json::json!({
        "format": "lineagefs-archive-audit/v1",
        "generated_at_ms": 1,
        "version": "test",
        "transactions": [{
            "id": tx["id"],
            "kind": tx["kind"],
            "status": "committed",
            "created_at_ms": tx["created_at_ms"],
            "restored_at_ms": null,
            "note": tx["note"],
            "moves": tx["moves"]
        }]
    });
    let backup_path = dir.path().join("archive-backup.json");
    std::fs::write(&backup_path, serde_json::to_vec_pretty(&backup).unwrap()).unwrap();
    let db2 = dir.path().join("test2.db");
    let scan2 = daemon()
        .args(["scan", "--root"])
        .arg(&root)
        .arg("--db")
        .arg(&db2)
        .arg("--json")
        .output()
        .unwrap();
    assert!(scan2.status.success(), "{}", String::from_utf8_lossy(&scan2.stderr));
    let verify = daemon()
        .args(["audit", "--db"])
        .arg(&db2)
        .arg("--restore-backup")
        .arg(&backup_path)
        .output()
        .unwrap();
    assert!(verify.status.success(), "{}", String::from_utf8_lossy(&verify.stderr));
    let verify_json: serde_json::Value = serde_json::from_slice(&verify.stdout).unwrap();
    assert_eq!(verify_json["dry_run"], true);
    assert_eq!(verify_json["missing_transactions"], 1);
    assert_eq!(verify_json["imported_transactions"], 0);
    let restore = daemon()
        .args(["audit", "--db"])
        .arg(&db2)
        .arg("--restore-backup")
        .arg(&backup_path)
        .arg("--apply")
        .output()
        .unwrap();
    assert!(restore.status.success(), "{}", String::from_utf8_lossy(&restore.stderr));
    let restore_json: serde_json::Value = serde_json::from_slice(&restore.stdout).unwrap();
    assert_eq!(restore_json["imported_transactions"], 1);
    let audit2 = daemon().args(["audit", "--db"]).arg(&db2).output().unwrap();
    let audit2_json: serde_json::Value = serde_json::from_slice(&audit2.stdout).unwrap();
    assert_eq!(audit2_json["total_transactions"], 1);
}
