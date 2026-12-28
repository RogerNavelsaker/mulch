use std::{
    fs,
    process::{Command, Output},
};

fn run(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ml"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}
fn json(out: &Output) -> serde_json::Value {
    assert!(
        out.status.success(),
        "status={} stdout={} stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
#[test]
fn full_cli_lifecycle_and_index_rebuild() {
    let dir = std::env::temp_dir().join(format!(
        "mulch-cli-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let init = json(&run(&dir, &["--json", "init"]));
    assert_eq!(init["ok"], true);
    assert!(dir.join(".mulch/records.jsonl").exists());
    assert!(
        fs::read_to_string(dir.join(".gitignore"))
            .unwrap()
            .contains(".mulch/index.db*")
    );
    let added = json(&run(
        &dir,
        &[
            "--json",
            "record",
            "rust",
            "--type",
            "convention",
            "--title",
            "Use errors",
            "--body",
            "Return anyhow errors",
            "--tag",
            "cli",
        ],
    ));
    let id = added["data"]["id"].as_str().unwrap();
    assert_eq!(added["data"]["domain"], "rust");
    assert_eq!(
        json(&run(&dir, &["--json", "show", id]))["data"]["title"],
        "Use errors"
    );
    let query = json(&run(
        &dir,
        &[
            "--json",
            "query",
            "anyhow",
            "--domain",
            "rust",
            "--type",
            "convention",
            "--tag",
            "cli",
        ],
    ));
    assert_eq!(query["data"].as_array().unwrap().len(), 1);
    assert!(dir.join(".mulch/index.db").exists());
    let prime = json(&run(&dir, &["--json", "prime", "--domain", "rust"]));
    assert!(prime["data"].as_str().unwrap().contains("Use errors"));
    let miss = json(&run(&dir, &["--json", "query", "absent"]));
    assert_eq!(miss["data"].as_array().unwrap().len(), 0);
    let deleted = json(&run(&dir, &["--json", "delete", id]));
    assert_eq!(deleted["data"]["deleted"], id);
    assert_eq!(
        json(&run(&dir, &["--json", "query"]))["data"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let _ = fs::remove_dir_all(dir);
}
