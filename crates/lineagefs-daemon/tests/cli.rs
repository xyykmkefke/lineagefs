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
