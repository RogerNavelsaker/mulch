use std::{
    fs,
    path::Path,
    process::{Command, Output},
    thread,
    time::Duration,
};

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mulch"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

#[test]
fn mulch_binary_name_and_completions_are_available() {
    let dir = temp_dir("completions");
    let help = Command::new(env!("CARGO_BIN_EXE_mulch"))
        .arg("--help")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("Usage: mulch "), "{help}");
    assert!(help.contains("doctor"));
    assert!(help.contains("completions"));

    let completions = run(&dir, &["completions", "bash"]);
    assert!(completions.status.success());
    let completions = String::from_utf8(completions.stdout).unwrap();
    assert!(completions.contains("mulch"));
    assert!(completions.contains("doctor"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn doctor_reports_missing_store_then_initialized_store() {
    let dir = temp_dir("doctor");
    let before = json(&run(&dir, &["--format", "json", "doctor"]));
    assert_eq!(before["data"]["store_root_exists"], false);

    let initialized = json(&run(&dir, &["--format", "json", "init"]));
    assert_eq!(initialized["ok"], true);
    let after = json(&run(&dir, &["--format", "json", "doctor"]));
    assert_eq!(after["data"]["store_root_exists"], true);
    assert_eq!(after["data"]["lock_writable"], true);
    assert_eq!(after["data"]["index_fresh"], false);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn query_recovers_from_corrupt_index_database() {
    let dir = temp_dir("corrupt-index");
    let expertise = dir.join(".mulch/expertise");
    fs::create_dir_all(&expertise).unwrap();
    fs::write(
        expertise.join("rust.jsonl"),
        r#"{"id":"stable","type":"convention","content":"recover this index"}"#,
    )
    .unwrap();
    let first = json(&run(&dir, &["--format", "json", "query", "recover"]));
    assert_eq!(first["data"].as_array().unwrap().len(), 1);

    fs::write(dir.join(".mulch/index.db"), b"corrupt database bytes").unwrap();
    let recovered = json(&run(&dir, &["--format", "json", "query", "recover"]));
    assert_eq!(recovered["data"][0]["id"], "stable");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn record_waits_for_exclusive_flock_and_writes_after_release() {
    let dir = temp_dir("flock-contention");
    let mulch = dir.join(".mulch");
    fs::create_dir_all(mulch.join("expertise")).unwrap();
    let lock_path = mulch.join(".lock");
    let held = rhizome::lock::FileLock::acquire(
        &lock_path,
        rhizome::lock::LockMode::Exclusive,
        Duration::from_secs(1),
    )
    .unwrap();
    let child_dir = dir.clone();
    let child = thread::spawn(move || {
        run(
            &child_dir,
            &[
                "--format",
                "json",
                "record",
                "rust",
                "written after lock release",
            ],
        )
    });
    thread::sleep(Duration::from_millis(150));
    assert!(
        !child.is_finished(),
        "record command bypassed the held flock"
    );
    drop(held);
    let output = child.join().unwrap();
    let record = json(&output);
    assert_eq!(record["data"]["content"], "written after lock release");
    assert_eq!(
        fs::read_to_string(mulch.join("expertise/rust.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    let _ = fs::remove_dir_all(dir);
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
fn temp_dir(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "mulch-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn upstream_jsonl_round_trip_and_cli_lifecycle_rebuild_index() {
    let dir = temp_dir("cli");
    let expertise = dir.join(".mulch/expertise");
    fs::create_dir_all(&expertise).unwrap();
    let fixture = include_str!("fixtures/upstream-failure.jsonl");
    fs::write(expertise.join("agents.jsonl"), fixture).unwrap();

    let init = json(&run(&dir, &["init"]));
    assert_eq!(init["ok"], true);
    assert!(expertise.is_dir());
    assert!(
        fs::read_to_string(dir.join(".gitignore"))
            .unwrap()
            .contains(".mulch/index.db*")
    );

    let toon = run(&dir, &["--format", "toon", "show", "mx-9ca813"]);
    assert!(toon.status.success());
    let toon = String::from_utf8(toon.stdout).unwrap();
    assert!(toon.starts_with("ok: true\ndata:"), "{toon}");
    assert!(toon.contains("classification: \"tactical\""), "{toon}");

    let known_id = "mx-9ca813";
    let upstream = json(&run(&dir, &["--format", "json", "show", known_id]));
    let upstream_record = &upstream["data"];
    let expected: serde_json::Value =
        serde_json::from_str(fixture.lines().next().unwrap()).unwrap();
    assert_eq!(upstream_record, &expected);

    let robot = json(&run(&dir, &["--robot", "show", known_id]));
    assert_eq!(robot["data"], expected);

    let filtered = json(&run(
        &dir,
        &[
            "--format", "json", "query", "--domain", "agents", "--type", "failure", "--tag",
            "watchdog",
        ],
    ));
    assert_eq!(filtered["data"].as_array().unwrap().len(), 2);
    assert!(dir.join(".mulch/index.db").exists());

    let added = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "Return anyhow errors",
            "--type",
            "convention",
            "--tag",
            "cli",
        ],
    ));
    let added_record = &added["data"];
    let added_id = added_record["id"].as_str().unwrap();
    assert_eq!(added_record["classification"], "tactical");
    assert_eq!(added_record["type"], "convention");
    assert_eq!(added_record["content"], "Return anyhow errors");
    assert!(!added_record.as_object().unwrap().contains_key("domain"));
    assert!(expertise.join("rust.jsonl").exists());

    let named = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "--type",
            "pattern",
            "--name",
            "result-pattern",
            "--description",
            "Use explicit results",
        ],
    ));
    assert_eq!(named["data"]["name"], "result-pattern");
    let reference = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "--type",
            "reference",
            "--name",
            "Rust book",
            "--description",
            "Language reference",
            "--files",
            "src/main.rs,Cargo.toml",
            "--tags",
            "docs,language",
            "--evidence-commit",
            "deadbeef",
        ],
    ));
    assert_eq!(reference["data"]["files"][0], "src/main.rs");
    assert_eq!(reference["data"]["tags"][1], "language");
    assert_eq!(reference["data"]["evidence"]["commit"], "deadbeef");
    let guide = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "--type",
            "guide",
            "--name",
            "Error guide",
            "--description",
            "How to return errors",
        ],
    ));
    assert_eq!(guide["data"]["type"], "guide");
    let failure = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "--type",
            "failure",
            "--description",
            "Bad error handling",
            "--resolution",
            "Return errors",
        ],
    ));
    assert_eq!(failure["data"]["resolution"], "Return errors");
    let decision = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "--type",
            "decision",
            "--title",
            "Use anyhow",
            "--rationale",
            "Simple propagation",
        ],
    ));
    assert_eq!(decision["data"]["rationale"], "Simple propagation");

    let query = json(&run(
        &dir,
        &["--format", "json", "query", "anyhow", "--domain", "rust"],
    ));
    assert_eq!(query["data"].as_array().unwrap().len(), 2);
    let prime = json(&run(
        &dir,
        &["--format", "json", "prime", "--domain", "rust"],
    ));
    assert!(
        prime["data"]
            .as_str()
            .unwrap()
            .contains("Return anyhow errors")
    );
    let deleted = json(&run(&dir, &["--format", "json", "delete", added_id]));
    assert_eq!(deleted["data"]["deleted"], added_id);
    assert!(
        !run(&dir, &["--format", "json", "show", added_id])
            .status
            .success()
    );
    let removed_fixture = json(&run(&dir, &["--format", "json", "delete", "mx-dc1c46"]));
    assert_eq!(removed_fixture["data"]["deleted"], "mx-dc1c46");

    let stored = fs::read_to_string(expertise.join("agents.jsonl")).unwrap();
    let stored_records: Vec<serde_json::Value> = stored
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        stored_records,
        fixture
            .lines()
            .filter(|line| !line.contains("mx-dc1c46"))
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>()
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn compatible_ids_links_and_legacy_jsonl() {
    let dir = temp_dir("compatibility");
    let expertise = dir.join(".mulch/expertise");
    fs::create_dir_all(&expertise).unwrap();
    fs::write(expertise.join("rust.jsonl"), "# comment\n{\"id\":\"mx-abcdef\",\"type\":\"convention\",\"content\":\"one\",\"outcome\":\"success\"}\n{\"id\":\"mx-ab1234\",\"type\":\"convention\",\"content\":\"two\"}\n").unwrap();
    let show = json(&run(&dir, &["--format", "json", "show", "abc", "ab1"]));
    assert_eq!(show["data"][0]["outcomes"][0], "success");
    assert_eq!(show["data"][1]["id"], "mx-ab1234");
    assert!(
        !run(&dir, &["--format", "json", "show", "ab"])
            .status
            .success()
    );
    let record = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "three",
            "--relates-to",
            "a,b",
            "--supersedes",
            "c, d",
        ],
    ));
    assert_eq!(record["data"]["relates_to"], serde_json::json!(["a", "b"]));
    assert_eq!(record["data"]["supersedes"], serde_json::json!(["c", "d"]));
    assert!(
        run(&dir, &["--format", "json", "delete", "abc"])
            .status
            .success()
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn output_args_and_version_are_available() {
    let dir = temp_dir("output-args");
    assert!(run(&dir, &["--version"]).status.success());
    let out = run(&dir, &["--format", "toon", "show", "missing"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("ok: false"));
    assert!(run(&dir, &["--format", "table", "init"]).status.success());
    let _ = fs::remove_dir_all(dir);
}

fn git(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn git_init(dir: &std::path::Path) {
    assert!(git(dir, &["init", "-q"]).status.success());
    assert!(
        git(dir, &["config", "user.name", "Mulch Test"])
            .status
            .success()
    );
    assert!(
        git(dir, &["config", "user.email", "mulch@example.invalid"])
            .status
            .success()
    );
}

#[test]
fn learn_since_suggests_domains_from_file_anchors_without_writing() {
    let dir = temp_dir("learn");
    git_init(&dir);
    fs::create_dir_all(dir.join(".mulch/expertise")).unwrap();
    fs::write(
        dir.join(".mulch/expertise/rust.jsonl"),
        r#"{"id":"one","type":"pattern","files":["src/lib.rs"]}"#,
    )
    .unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/lib.rs"), "base\n").unwrap();
    assert!(git(&dir, &["add", "."]).status.success());
    assert!(git(&dir, &["commit", "-qm", "base"]).status.success());
    fs::write(dir.join("src/lib.rs"), "changed\n").unwrap();
    fs::write(dir.join("unmatched.txt"), "new\n").unwrap();
    let result = json(&run(
        &dir,
        &["--format", "json", "learn", "--since", "HEAD"],
    ));
    assert_eq!(
        result["data"]["changedFiles"],
        serde_json::json!(["src/lib.rs"])
    );
    assert_eq!(result["data"]["suggestedDomains"][0]["domain"], "rust");
    assert_eq!(result["data"]["unmatchedFiles"], serde_json::json!([]));
    fs::write(dir.join("line\nbreak.rs"), "new\n").unwrap();
    assert!(git(&dir, &["add", "--", "line\nbreak.rs"]).status.success());
    let result = json(&run(
        &dir,
        &["--format", "json", "learn", "--since", "HEAD"],
    ));
    assert!(
        result["data"]["changedFiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file == "line\nbreak.rs")
    );
    assert!(
        !run(&dir, &["--format", "json", "learn", "--since=--output"])
            .status
            .success()
    );
    let status = String::from_utf8(git(&dir, &["status", "--porcelain"]).stdout).unwrap();
    assert!(status.contains("M src/lib.rs"));
    assert!(status.contains("?? unmatched.txt"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn sync_handles_clean_dirty_invalid_and_unrelated_staged_paths() {
    let dir = temp_dir("sync");
    git_init(&dir);
    json(&run(&dir, &["--format", "json", "init"]));
    fs::remove_file(dir.join(".gitignore")).unwrap();
    json(&run(&dir, &["--format", "json", "add", "rust"]));
    assert!(git(&dir, &["add", "."]).status.success());
    assert!(git(&dir, &["commit", "-qm", "base"]).status.success());
    let clean = json(&run(&dir, &["--format", "json", "sync"]));
    assert_eq!(clean["data"]["committed"], false);

    fs::write(dir.join(".mulch/index.db"), "runtime database").unwrap();
    fs::write(dir.join(".mulch/index.db-wal"), "runtime wal").unwrap();
    fs::write(dir.join(".mulch/.index-source.jsonl"), "runtime source").unwrap();
    let before = git(&dir, &["status", "--porcelain", "--untracked-files=all"]).stdout;
    let runtime_only = json(&run(&dir, &["--format", "json", "sync", "--no-validate"]));
    assert_eq!(runtime_only["data"]["committed"], false);
    assert_eq!(
        git(&dir, &["status", "--porcelain", "--untracked-files=all"]).stdout,
        before
    );
    assert!(
        git(&dir, &["add", "--", ".mulch/index.db"])
            .status
            .success()
    );

    fs::write(
        dir.join(".mulch/expertise/rust.jsonl"),
        "{\"id\":\"one\",\"type\":\"convention\",\"content\":\"valid\"}\n",
    )
    .unwrap();
    fs::write(dir.join("outside.txt"), "other\n").unwrap();
    assert!(git(&dir, &["add", "outside.txt"]).status.success());
    let blocked = run(&dir, &["--format", "json", "sync"]);
    assert!(!blocked.status.success());
    let staged = git(&dir, &["diff", "--cached", "--name-only"]).stdout;
    assert!(
        staged
            .windows(b"outside.txt".len())
            .any(|path| path == b"outside.txt")
    );
    assert!(
        staged
            .windows(b".mulch/index.db".len())
            .any(|path| path == b".mulch/index.db")
    );

    assert!(git(&dir, &["reset", "-q", "outside.txt"]).status.success());
    let synced = json(&run(
        &dir,
        &["--format", "json", "sync", "--message", "mulch test sync"],
    ));
    assert_eq!(synced["data"]["committed"], true);
    let committed: Vec<_> = git(
        &dir,
        &["show", "--pretty=format:", "--name-only", "-z", "HEAD"],
    )
    .stdout
    .split(|byte| *byte == 0)
    .filter(|path| !path.is_empty())
    .map(|path| String::from_utf8_lossy(path).into_owned())
    .collect();
    assert_eq!(committed, vec![".mulch/expertise/rust.jsonl"]);
    let status = git(&dir, &["status", "--porcelain", "--untracked-files=all"]).stdout;
    assert!(status.starts_with(b"A  .mulch/index.db\n"));
    assert!(
        status
            .windows(b".mulch/index.db".len())
            .any(|path| path == b".mulch/index.db")
    );
    assert!(
        status
            .windows(b".mulch/.index-source.jsonl".len())
            .any(|path| path == b".mulch/.index-source.jsonl")
    );
    assert_eq!(
        String::from_utf8(git(&dir, &["log", "-1", "--format=%s"]).stdout)
            .unwrap()
            .trim(),
        "mulch test sync"
    );

    fs::write(
        dir.join(".mulch/expertise/rust.jsonl"),
        "{\"id\":\"bad\",\"type\":\"convention\"}\n",
    )
    .unwrap();
    assert!(!run(&dir, &["--format", "json", "sync"]).status.success());
    let skipped_validation = json(&run(&dir, &["--format", "json", "sync", "--no-validate"]));
    assert_eq!(skipped_validation["data"]["validated"], false);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn sync_without_validation_holds_exclusive_store_lock() {
    let dir = temp_dir("sync-lock");
    git_init(&dir);
    json(&run(&dir, &["--format", "json", "init"]));
    json(&run(&dir, &["--format", "json", "add", "rust"]));
    assert!(git(&dir, &["add", "."]).status.success());
    assert!(git(&dir, &["commit", "-qm", "base"]).status.success());
    fs::write(dir.join(".mulch/expertise/rust.jsonl"), "not valid json\n").unwrap();
    let held = rhizome::lock::FileLock::acquire(
        &dir.join(".mulch/.lock"),
        rhizome::lock::LockMode::Shared,
        std::time::Duration::from_secs(1),
    )
    .unwrap();
    let child_dir = dir.clone();
    let child =
        std::thread::spawn(move || run(&child_dir, &["--format", "json", "sync", "--no-validate"]));
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert!(!child.is_finished(), "sync bypassed the held store lock");
    drop(held);
    assert!(child.join().unwrap().status.success());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn identical_records_deduplicate_with_content_ids() {
    let dir = temp_dir("dedup");
    let first = json(&run(&dir, &["--format", "json", "record", "rust", "same"]));
    let second = json(&run(&dir, &["--format", "json", "record", "rust", "same"]));
    let id = first["data"]["id"].as_str().unwrap();
    assert_eq!(id.len(), 9);
    assert_eq!(first["data"]["id"], second["data"]["id"]);
    assert_eq!(
        fs::read_to_string(dir.join(".mulch/expertise/rust.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn init_from_subdirectory_writes_store_metadata_at_root() {
    let dir = temp_dir("init-subdir");
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir(dir.join("child")).unwrap();
    assert!(
        run(&dir.join("child"), &["--format", "json", "init"])
            .status
            .success()
    );
    assert!(dir.join(".mulch/mulch.config.yaml").exists());
    assert!(dir.join(".mulch/README.md").exists());
    assert!(
        fs::read_to_string(dir.join(".mulch/.gitattributes"))
            .unwrap()
            .contains("merge=mulch-jsonl")
    );
    assert!(dir.join(".gitignore").exists());
    assert!(!dir.join("child/.gitignore").exists());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn tier_four_domain_edit_validate_and_archive() {
    let dir = temp_dir("tier-four");
    json(&run(&dir, &["--format", "json", "init"]));
    json(&run(&dir, &["add", "rust", "--format", "json"]));
    assert!(
        fs::read_to_string(dir.join(".mulch/mulch.config.yaml"))
            .unwrap()
            .contains("rust")
    );
    let record = json(&run(
        &dir,
        &["--format", "json", "record", "rust", "original"],
    ));
    let id = record["data"]["id"].as_str().unwrap();
    let edited = json(&run(
        &dir,
        &["--format", "json", "edit", id, "--content", "edited"],
    ));
    assert_eq!(edited["data"]["content"], "edited");
    let outcome = json(&run(&dir, &["--format", "json", "outcome", id, "success"]));
    assert_eq!(outcome["data"]["outcomes"][0], "success");
    assert_eq!(
        json(&run(&dir, &["--format", "json", "validate"]))["data"]["valid"],
        true
    );
    assert_eq!(
        json(&run(&dir, &["--format", "json", "status"]))["data"]["records"],
        1
    );
    assert_eq!(
        json(&run(&dir, &["--format", "json", "archive", id]))["data"]["archived"],
        1
    );
    assert_eq!(
        json(&run(&dir, &["--format", "json", "prune", "--hard"]))["data"]["pruned"],
        1
    );
    assert!(
        run(&dir, &["--format", "json", "delete-domain", "rust"])
            .status
            .success()
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn search_and_budgeted_prime() {
    let dir = temp_dir("search-prime");
    let first = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "helpful compiler errors",
        ],
    ));
    json(&run(
        &dir,
        &["--format", "json", "record", "rust", "unrelated topic"],
    ));
    let id = first["data"]["id"].as_str().unwrap();
    let search = json(&run(&dir, &["--format", "json", "search", "compiler"]));
    assert_eq!(search["data"][0]["id"], id);
    let prime = json(&run(
        &dir,
        &[
            "--format", "json", "prime", "--render", "ids", "--budget", "3",
        ],
    ));
    assert!(prime["data"].as_str().unwrap().len() <= 12);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn validate_rejects_missing_required_record_fields() {
    let dir = temp_dir("invalid-record");
    let expertise = dir.join(".mulch/expertise");
    fs::create_dir_all(&expertise).unwrap();
    fs::write(
        expertise.join("rust.jsonl"),
        "{\"id\":\"mx-123456\",\"type\":\"failure\",\"description\":\"oops\"}\n",
    )
    .unwrap();
    let out = run(&dir, &["--format", "json", "validate"]);
    assert!(!out.status.success());
    let response: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(response["ok"], false);
    assert!(
        response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("resolution")
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn prune_archives_stale_records_and_restore_round_trips() {
    let dir = temp_dir("prune-restore");
    let old = json(&run(&dir, &["--format", "json", "record", "rust", "old"]));
    let old_id = old["data"]["id"].as_str().unwrap();
    json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "new",
            "--supersedes",
            old_id,
        ],
    ));
    let deprecated = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "obsolete",
            "--status",
            "deprecated",
        ],
    ));
    let dep_id = deprecated["data"]["id"].as_str().unwrap();
    assert_eq!(
        json(&run(&dir, &["--format", "json", "prune", "--dry-run"]))["data"]["pruned"],
        2
    );
    assert!(!dir.join(".mulch/archive/rust.jsonl").exists());
    assert_eq!(
        json(&run(&dir, &["--format", "json", "prune"]))["data"]["pruned"],
        2
    );
    let archive = fs::read_to_string(dir.join(".mulch/archive/rust.jsonl")).unwrap();
    assert!(archive.contains(old_id) && archive.contains(dep_id));
    assert_eq!(
        json(&run(&dir, &["--format", "json", "restore", old_id]))["data"]["restored"],
        old_id
    );
    assert_eq!(
        json(&run(&dir, &["--format", "json", "show", old_id]))["data"],
        old["data"]
    );
    assert_eq!(
        json(&run(
            &dir,
            &["--format", "json", "prune", "--hard", "--dry-run"]
        ))["data"]["pruned"],
        2
    );
    assert!(dir.join(".mulch/archive/rust.jsonl").exists());
    assert_eq!(
        json(&run(&dir, &["--format", "json", "prune", "--hard"]))["data"]["pruned"],
        2
    );
    assert!(!dir.join(".mulch/archive/rust.jsonl").exists());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn prime_filters_stale_records_and_all_marks_them() {
    let dir = temp_dir("prime-stale");
    let old = json(&run(&dir, &["--format", "json", "record", "rust", "old"]));
    let old_id = old["data"]["id"].as_str().unwrap();
    let new = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "other",
            "new",
            "--supersedes",
            old_id,
        ],
    ));
    let deprecated = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "obsolete",
            "--status",
            "deprecated",
        ],
    ));
    let dep_id = deprecated["data"]["id"].as_str().unwrap();
    let prime = json(&run(&dir, &["--format", "json", "prime"]));
    let text = prime["data"].as_str().unwrap();
    assert!(!text.contains(old_id) && !text.contains(dep_id));
    assert!(text.contains(new["data"]["id"].as_str().unwrap()));
    let prime = json(&run(
        &dir,
        &["--format", "json", "prime", "--all", "--domain", "rust"],
    ));
    let text = prime["data"].as_str().unwrap();
    assert!(text.contains(old_id) && text.contains("[superseded]"));
    assert!(text.contains(dep_id) && text.contains("[deprecated]"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn trust_recall_outcomes_and_tripwires() {
    let dir = temp_dir("trust-recall");
    let candidate = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "candidate guidance",
            "--files",
            "src/lib.rs",
            "--revive-when",
            "path_exists:revive",
            "--shelf-life-days",
            "0",
        ],
    ));
    let id = candidate["data"]["id"].as_str().unwrap();
    assert_eq!(candidate["data"]["authority"], "candidate");
    let canonical = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "trusted guidance",
            "--authority",
            "canonical",
            "--files",
            "src/lib.rs",
        ],
    ));
    let canonical_id = canonical["data"]["id"].as_str().unwrap();
    let curated = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "curated guidance",
            "--state",
            "curated",
        ],
    ));
    let curated_id = curated["data"]["id"].as_str().unwrap();
    let prime = json(&run(&dir, &["--format", "json", "prime"]));
    let text = prime["data"].as_str().unwrap();
    assert!(text.find(canonical_id).unwrap() < text.find(curated_id).unwrap());
    assert!(text.find(curated_id).unwrap() < text.find(id).unwrap());
    assert!(text.contains("[candidate]"));
    let recall = json(&run(
        &dir,
        &["--format", "json", "recall", "--path", "src/*.rs"],
    ));
    assert_eq!(recall["data"].as_array().unwrap().len(), 2);
    let limited = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "recall",
            "--path",
            "src/lib.rs",
            "--budget-tokens",
            "1",
        ],
    ));
    assert!(limited["data"].as_array().unwrap().is_empty());
    let promoted = json(&run(&dir, &["--format", "json", "promote", id]));
    assert_eq!(promoted["data"]["authority"], "canonical");
    let helpful = json(&run(
        &dir,
        &["--format", "json", "outcome", id, "--signal", "helpful"],
    ));
    assert_eq!(helpful["data"]["helpful_count"], 1.0);
    let expertise = dir.join(".mulch/expertise/rust.jsonl");
    let contents = fs::read_to_string(&expertise).unwrap();
    let lines: Vec<_> = contents
        .lines()
        .map(|line| {
            let mut record: serde_json::Value = serde_json::from_str(line).unwrap();
            if record["id"] == id {
                record["outcome_updated_at"] = (chrono::Utc::now() - chrono::Duration::days(90))
                    .to_rfc3339()
                    .into();
            }
            serde_json::to_string(&record).unwrap()
        })
        .collect();
    fs::write(&expertise, format!("{}\n", lines.join("\n"))).unwrap();
    let harmful = json(&run(
        &dir,
        &[
            "--format", "json", "outcome", id, "--signal", "harmful", "--reason", "bad",
        ],
    ));
    assert!((harmful["data"]["helpful_count"].as_f64().unwrap() - 0.5).abs() < 0.001);
    assert_eq!(harmful["data"]["harmful_count"], 4.0);
    let stale = json(&run(&dir, &["--format", "json", "stale"]));
    assert_eq!(stale["data"].as_array().unwrap().len(), 2);
    let before = fs::read(&expertise).unwrap();
    let tripwire = json(&run(&dir, &["--format", "json", "tripwire", "check"]));
    assert!(tripwire["data"].as_array().unwrap().is_empty());
    fs::write(dir.join("revive"), "").unwrap();
    let tripwire = json(&run(&dir, &["--format", "json", "tripwire", "check"]));
    assert_eq!(tripwire["data"][0]["id"], id);
    assert_eq!(before, fs::read(&expertise).unwrap());
    let failure = json(&run(
        &dir,
        &[
            "--format",
            "json",
            "record",
            "rust",
            "build failure",
            "--type",
            "failure",
            "--resolution",
            "fix it",
            "--command",
            "cargo test*",
        ],
    ));
    let preflight = json(&run(
        &dir,
        &["--format", "json", "preflight", "--cmd", "cargo test --all"],
    ));
    assert_eq!(preflight["data"][0]["id"], failure["data"]["id"]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn merge_driver_merges_cleanly_and_exits_nonzero_on_conflict() {
    let dir = temp_dir("merge-driver");
    let base = dir.join("base.jsonl");
    let ours = dir.join("ours.jsonl");
    let theirs = dir.join("theirs.jsonl");

    fs::write(&base, "{\"id\":\"mx-1\",\"content\":\"base\"}\n").unwrap();
    fs::write(
        &ours,
        "{\"id\":\"mx-1\",\"content\":\"base\"}\n{\"id\":\"mx-2\",\"content\":\"ours\"}\n",
    )
    .unwrap();
    fs::write(
        &theirs,
        "{\"id\":\"mx-1\",\"content\":\"base\"}\n{\"id\":\"mx-3\",\"content\":\"theirs\"}\n",
    )
    .unwrap();

    let ok = run(
        &dir,
        &[
            "merge-driver",
            base.to_str().unwrap(),
            ours.to_str().unwrap(),
            theirs.to_str().unwrap(),
        ],
    );
    assert!(ok.status.success(), "clean merge should succeed");
    let merged = fs::read_to_string(&ours).unwrap();
    assert!(merged.contains("mx-1"));
    assert!(merged.contains("mx-2"));
    assert!(merged.contains("mx-3"));

    // Conflict: both modify mx-1 differently
    fs::write(&ours, "{\"id\":\"mx-1\",\"content\":\"ours-edit\"}\n").unwrap();
    fs::write(&theirs, "{\"id\":\"mx-1\",\"content\":\"theirs-edit\"}\n").unwrap();
    let conflict = run(
        &dir,
        &[
            "merge-driver",
            base.to_str().unwrap(),
            ours.to_str().unwrap(),
            theirs.to_str().unwrap(),
        ],
    );
    assert!(!conflict.status.success(), "conflict should exit non-zero");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn quiet_suppresses_output_on_success_and_error() {
    let dir = temp_dir("quiet");
    let init = run(&dir, &["--quiet", "init"]);
    assert!(init.status.success());
    assert!(init.stdout.is_empty());
    assert!(init.stderr.is_empty());

    let err = run(&dir, &["--quiet", "show", "mx-missing"]);
    assert!(!err.status.success());
    assert!(err.stdout.is_empty());
    assert!(err.stderr.is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn early_parse_errors_emit_machine_failure_in_robot_and_json_modes() {
    let dir = temp_dir("early-parse");
    let out = run(&dir, &["--robot", "nonexistent-subcommand"]);
    assert!(!out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"]["code"], "usage");

    let out_json = run(&dir, &["--format", "json", "nonexistent-subcommand"]);
    assert!(!out_json.status.success());
    let v_json: serde_json::Value = serde_json::from_slice(&out_json.stdout).unwrap();
    assert_eq!(v_json["ok"], false);
    assert_eq!(v_json["error"]["code"], "usage");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn doctor_reports_index_fresh_after_query() {
    let dir = temp_dir("doctor-fresh");
    assert!(run(&dir, &["init"]).status.success());
    assert!(run(&dir, &["add", "foo"]).status.success());
    assert!(
        run(&dir, &["record", "foo", "always test"])
            .status
            .success()
    );
    assert!(run(&dir, &["query", "always"]).status.success());

    let doc = run(&dir, &["doctor", "--format", "json"]);
    assert!(doc.status.success());
    let v: serde_json::Value = serde_json::from_slice(&doc.stdout).unwrap();
    assert_eq!(v["data"]["index_fresh"], true);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn show_missing_format_json_returns_not_found_and_exit_3() {
    let dir = temp_dir("show-missing");
    assert!(run(&dir, &["init"]).status.success());
    let out = run(&dir, &["show", "missing", "--format", "json"]);
    assert_eq!(out.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"]["code"], "not_found");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn merge_driver_conflict_returns_exit_4() {
    let dir = temp_dir("merge-conflict");
    let base = dir.join("base.jsonl");
    let ours = dir.join("ours.jsonl");
    let theirs = dir.join("theirs.jsonl");
    fs::write(&base, "{\"id\":\"mx-111111\",\"content\":\"base\"}\n").unwrap();
    fs::write(&ours, "{\"id\":\"mx-111111\",\"content\":\"ours\"}\n").unwrap();
    fs::write(&theirs, "{\"id\":\"mx-111111\",\"content\":\"theirs\"}\n").unwrap();

    let out = run(
        &dir,
        &[
            "merge-driver",
            base.to_str().unwrap(),
            ours.to_str().unwrap(),
            theirs.to_str().unwrap(),
        ],
    );
    assert_eq!(out.status.code(), Some(4));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn concurrent_query_and_search_and_piped_stdout_usage_error() {
    let dir = temp_dir("concurrent-query");
    assert!(run(&dir, &["init"]).status.success());
    assert!(run(&dir, &["add", "foo"]).status.success());
    assert!(
        run(&dir, &["record", "foo", "concurrent item"])
            .status
            .success()
    );

    let handles: Vec<_> = (0..4)
        .map(|i| {
            let d = dir.clone();
            std::thread::spawn(move || {
                let args = if i % 2 == 0 {
                    ["query", "concurrent"]
                } else {
                    ["search", "concurrent"]
                };
                let out = run(&d, &args);
                assert!(out.status.success(), "failed on {i}: {:?}", out.stderr);
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }

    let piped = run(&dir, &["nonexistent-subcommand"]);
    assert_eq!(piped.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_slice(&piped.stdout).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"]["code"], "usage");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn init_in_git_repo_configures_merge_driver_and_replaces_union() {
    let dir = temp_dir("init-git-merge");
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir_all(dir.join(".mulch")).unwrap();
    fs::write(
        dir.join(".mulch/.gitattributes"),
        "expertise/*.jsonl merge=union\n",
    )
    .unwrap();

    let initialized = json(&run(&dir, &["--format", "json", "init"]));
    assert_eq!(initialized["ok"], true);

    let attrs = fs::read_to_string(dir.join(".mulch/.gitattributes")).unwrap();
    assert!(attrs.contains("expertise/*.jsonl merge=mulch-jsonl"));
    assert!(!attrs.contains("merge=union"));

    let driver = Command::new("git")
        .args(["config", "--get", "merge.mulch-jsonl.driver"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(driver.status.success());
    assert_eq!(
        String::from_utf8_lossy(&driver.stdout).trim(),
        "mulch merge-driver %O %A %B %P"
    );

    let name = Command::new("git")
        .args(["config", "--get", "merge.mulch-jsonl.name"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(name.status.success());
    assert_eq!(
        String::from_utf8_lossy(&name.stdout).trim(),
        "mulch JSONL 3-way merge by row id"
    );

    let doctor = json(&run(&dir, &["--format", "json", "doctor"]));
    assert_eq!(doctor["data"]["merge_strategy"]["status"], "ok");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn doctor_reports_union_missing_and_unregistered_merge_strategy() {
    let dir = temp_dir("doctor-merge-strategy");
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status()
            .unwrap()
            .success()
    );
    json(&run(&dir, &["--format", "json", "init"]));
    assert_eq!(
        json(&run(&dir, &["--format", "json", "doctor"]))["data"]["merge_strategy"]["status"],
        "ok"
    );

    assert!(
        Command::new("git")
            .args(["config", "--unset", "merge.mulch-jsonl.driver"])
            .current_dir(&dir)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(
        json(&run(&dir, &["--format", "json", "doctor"]))["data"]["merge_strategy"]["status"],
        "unregistered"
    );

    fs::write(
        dir.join(".mulch/.gitattributes"),
        "expertise/*.jsonl merge=union\n",
    )
    .unwrap();
    assert_eq!(
        json(&run(&dir, &["--format", "json", "doctor"]))["data"]["merge_strategy"]["status"],
        "union"
    );

    fs::remove_file(dir.join(".mulch/.gitattributes")).unwrap();
    assert_eq!(
        json(&run(&dir, &["--format", "json", "doctor"]))["data"]["merge_strategy"]["status"],
        "missing"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn merge_driver_accepts_optional_fourth_path_arg() {
    let dir = temp_dir("merge-driver-4th-arg");
    let base = dir.join("base.jsonl");
    let ours = dir.join("ours.jsonl");
    let theirs = dir.join("theirs.jsonl");
    fs::write(&base, "{\"id\":\"a\",\"content\":\"base\"}\n").unwrap();
    fs::write(&ours, "{\"id\":\"a\",\"content\":\"base\"}\n").unwrap();
    fs::write(&theirs, "{\"id\":\"a\",\"content\":\"base\"}\n").unwrap();

    let out = run(
        &dir,
        &[
            "merge-driver",
            base.to_str().unwrap(),
            ours.to_str().unwrap(),
            theirs.to_str().unwrap(),
            ".mulch/expertise/sample.jsonl",
        ],
    );
    assert!(out.status.success(), "stderr: {:?}", out.stderr);
    let _ = fs::remove_dir_all(dir);
}
