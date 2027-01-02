use anyhow::{Context, bail};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use rhizome::{
    capabilities::{format_capabilities, from_clap},
    completions::CompletionShell,
    index, jsonl,
    lock::{FileLock, LockMode},
    output::{Envelope, ErrorCode, ExitCode, OutputArgs, OutputMode},
    ui::{self, DiagnosticLevel, Icon, Style},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Parser)]
#[command(
    name = "mulch",
    version,
    about = "Git-native structured expertise store"
)]
struct Cli {
    #[command(flatten)]
    output: OutputArgs,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum Command {
    Init,
    Add {
        domain: String,
    },
    DeleteDomain {
        domain: String,
    },
    Status,
    Search {
        text: String,
        #[arg(long)]
        domain: Option<String>,
    },
    Validate,
    /// Suggest expertise domains for files changed since a Git ref.
    Learn {
        #[arg(long, default_value = "HEAD~1")]
        since: String,
    },
    /// Validate, stage, and commit .mulch/ changes.
    Sync {
        #[arg(long)]
        message: Option<String>,
        #[arg(long = "no-validate", action = clap::ArgAction::SetFalse, default_value_t = true)]
        validate: bool,
    },
    Edit {
        id: String,
        #[arg(long)]
        content: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        status: Option<String>,
    },
    Outcome {
        id: String,
        outcome: Option<String>,
        #[arg(long, value_parser = ["helpful", "harmful"], conflicts_with = "outcome")]
        signal: Option<String>,
        #[arg(long, requires = "signal")]
        reason: Option<String>,
    },
    Promote {
        id: String,
    },
    Recall {
        #[arg(long)]
        path: String,
        #[arg(long)]
        budget_tokens: Option<usize>,
    },
    Preflight {
        #[arg(long)]
        cmd: String,
    },
    Stale,
    Tripwire {
        #[command(subcommand)]
        command: TripwireCommand,
    },
    Archive {
        ids: Vec<String>,
    },
    /// Archive deprecated and superseded records.
    Prune {
        /// Permanently delete stale records and the archive.
        #[arg(long)]
        hard: bool,
        /// Report the number of records without changing files.
        #[arg(long)]
        dry_run: bool,
    },
    /// Restore an archived record to its domain.
    Restore {
        id: String,
    },
    Compact,
    Doctor,
    MergeDriver {
        base: PathBuf,
        ours: PathBuf,
        theirs: PathBuf,
        #[allow(dead_code)]
        path: Option<PathBuf>,
    },
    Capabilities,
    Completions {
        shell: CompletionShell,
    },
    Record {
        domain: String,
        content: Option<String>,
        #[arg(long, visible_alias = "state", value_parser = ["canonical", "curated", "candidate"], default_value = "candidate")]
        authority: String,
        #[arg(long, value_parser = ["human", "agent"], default_value = "agent")]
        provenance: String,
        #[arg(long)]
        revive_when: Option<String>,
        #[arg(long)]
        shelf_life_days: Option<u64>,
        #[arg(long)]
        command: Option<String>,
        #[arg(long, default_value = "convention")]
        r#type: String,
        #[arg(long, value_enum, default_value = "tactical")]
        classification: Classification,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        resolution: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        rationale: Option<String>,
        #[arg(long)]
        date: Option<String>,
        #[arg(long)]
        files: Option<String>,
        #[arg(long = "tag", visible_alias = "tags")]
        tags: Vec<String>,
        #[arg(long = "relates-to")]
        relates_to: Vec<String>,
        #[arg(long)]
        supersedes: Vec<String>,
        #[arg(long = "dir-anchor")]
        dir_anchors: Vec<String>,
        #[arg(long)]
        owner: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long = "evidence-commit")]
        evidence_commit: Option<String>,
        #[arg(long = "evidence-date")]
        evidence_date: Option<String>,
        #[arg(long = "evidence-issue")]
        evidence_issue: Option<String>,
        #[arg(long = "evidence-file")]
        evidence_file: Option<String>,
        #[arg(long = "evidence-bead")]
        evidence_bead: Option<String>,
        #[arg(long = "evidence-seeds")]
        evidence_seeds: Option<String>,
        #[arg(long = "evidence-gh")]
        evidence_gh: Option<String>,
        #[arg(long = "evidence-linear")]
        evidence_linear: Option<String>,
    },
    Query {
        text: Option<String>,
        #[arg(long)]
        domain: Option<String>,
        #[arg(long = "type")]
        r#type: Option<String>,
        #[arg(long)]
        tag: Option<String>,
    },
    Prime {
        /// Include deprecated and superseded records, with status markers.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        domain: Option<String>,
        #[arg(long)]
        budget: Option<usize>,
        #[arg(long, value_delimiter = ',')]
        files: Vec<String>,
        #[arg(long, value_enum, default_value = "markdown")]
        render: Render,
    },
    Show {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    Delete {
        id: String,
    },
}
#[derive(Subcommand)]
enum TripwireCommand {
    Check,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Render {
    Markdown,
    Compact,
    Xml,
    Plain,
    Ids,
}
#[derive(Default, Deserialize, Serialize)]
struct Config {
    #[serde(default)]
    domains: Vec<String>,
    #[serde(flatten)]
    extra: std::collections::BTreeMap<String, serde_yaml::Value>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Classification {
    Foundational,
    Tactical,
    Observational,
}
impl std::fmt::Display for Classification {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = match self {
            Self::Foundational => "foundational",
            Self::Tactical => "tactical",
            Self::Observational => "observational",
        };
        f.write_str(value)
    }
}

type Record = Value;

struct RecordOptions {
    content: Option<String>,
    authority: String,
    provenance: String,
    revive_when: Option<String>,
    shelf_life_days: Option<u64>,
    command: Option<String>,
    name: Option<String>,
    description: Option<String>,
    resolution: Option<String>,
    title: Option<String>,
    rationale: Option<String>,
    date: Option<String>,
    files: Option<String>,
    tags: Vec<String>,
    relates_to: Vec<String>,
    supersedes: Vec<String>,
    dir_anchors: Vec<String>,
    owner: Option<String>,
    status: Option<String>,
    evidence: Map<String, Value>,
}

fn paths() -> anyhow::Result<(PathBuf, PathBuf, PathBuf)> {
    let cwd = std::env::current_dir()?;
    let repo = rhizome::StoreRef::discover(&cwd, "mulch", ".mulch")
        .map(|store| store.root)
        .or_else(|| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(&cwd)
                .args(["rev-parse", "--show-toplevel"])
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            Some(PathBuf::from(String::from_utf8(output.stdout).ok()?.trim()))
        })
        .unwrap_or(cwd);
    let root = repo.join(".mulch");
    Ok((
        root.join("expertise"),
        root.join("index.db"),
        root.join(".lock"),
    ))
}
fn domain_path(dir: &Path, domain: &str) -> anyhow::Result<PathBuf> {
    if domain.is_empty()
        || !domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("invalid domain: {domain}");
    }
    Ok(dir.join(format!("{domain}.jsonl")))
}
fn read_records(path: &Path) -> anyhow::Result<Vec<Record>> {
    if !path.exists() {
        return Ok(vec![]);
    }
    use std::io::BufRead;
    let file = fs::File::open(path)?;
    let reader = io::BufReader::new(file);
    let mut records = Vec::new();
    for (index, line) in reader.lines().enumerate() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut record: Value = serde_json::from_str(trimmed)
            .with_context(|| format!("{}:{}", path.display(), index + 1))?;
        if let Some(object) = record.as_object_mut()
            && let Some(outcome) = object.remove("outcome")
        {
            object.entry("outcomes").or_insert_with(|| match outcome {
                Value::Array(_) => outcome,
                other => Value::Array(vec![other]),
            });
        }
        records.push(record);
    }
    Ok(records)
}
fn write_records(path: &Path, records: &[Record]) -> anyhow::Result<()> {
    jsonl::atomic_write_jsonl(path, records)?;
    Ok(())
}
fn read_all(dir: &Path) -> anyhow::Result<Vec<(String, Record)>> {
    let mut all = Vec::new();
    if !dir.exists() {
        return Ok(all);
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "jsonl") {
            continue;
        }
        let Some(domain) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        all.extend(
            read_records(&path)?
                .into_iter()
                .map(|record| (domain.to_owned(), record)),
        );
    }
    Ok(all)
}
fn record_id(record: &Record) -> Option<&str> {
    record.get("id").and_then(Value::as_str)
}
fn superseded_ids(all: &[(String, Record)]) -> std::collections::HashSet<String> {
    all.iter()
        .flat_map(|(_, record)| {
            record
                .get("supersedes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
        })
        .collect()
}
fn stale(record: &Record, superseded: &std::collections::HashSet<String>) -> bool {
    record.get("retracted_by").is_some_and(|v| !v.is_null())
        || record.get("status").and_then(Value::as_str) == Some("deprecated")
        || record_id(record).is_some_and(|id| superseded.contains(id))
}
fn authority_rank(record: &Record) -> u8 {
    match record
        .get("authority")
        .or_else(|| record.get("state"))
        .and_then(Value::as_str)
    {
        Some("canonical") => 2,
        Some("curated") => 1,
        _ => 0,
    }
}
fn anchors(record: &Record) -> impl Iterator<Item = &str> {
    ["files", "dir_anchors"].into_iter().flat_map(|key| {
        record
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    })
}
fn matches_path(record: &Record, path: &str) -> bool {
    anchors(record).any(|anchor| {
        anchor == path
            || path.starts_with(&format!("{anchor}/"))
            || anchor.starts_with(&format!("{path}/"))
            || glob::Pattern::new(anchor).is_ok_and(|p| p.matches(path))
            || glob::Pattern::new(path).is_ok_and(|p| p.matches(anchor))
    })
}
fn config_path(records: &Path) -> anyhow::Result<PathBuf> {
    Ok(records
        .parent()
        .context("missing store root")?
        .join("mulch.config.yaml"))
}
fn read_config(records: &Path) -> anyhow::Result<Config> {
    let path = config_path(records)?;
    if path.exists() {
        Ok(serde_yaml::from_str(&fs::read_to_string(path)?)?)
    } else {
        Ok(Config::default())
    }
}
fn write_config(records: &Path, config: &Config) -> anyhow::Result<()> {
    let path = config_path(records)?;
    fs::create_dir_all(path.parent().context("missing config parent")?)?;
    jsonl::atomic_write(&path, serde_yaml::to_string(config)?.as_bytes())?;
    Ok(())
}
fn update_record(
    records: &Path,
    id: &str,
    change: impl FnOnce(&mut Record) -> anyhow::Result<()>,
) -> anyhow::Result<Record> {
    let all = read_all(records)?;
    let resolved = resolve_id(&all, id)?;
    let domain = &all
        .iter()
        .find(|(_, record)| record_id(record) == Some(resolved.as_str()))
        .context("record not found")?
        .0;
    let path = domain_path(records, domain)?;
    let mut list = read_records(&path)?;
    let record = list
        .iter_mut()
        .find(|record| record_id(record) == Some(resolved.as_str()))
        .context("record not found")?;
    change(record)?;
    let result = record.clone();
    write_records(&path, &list)?;
    Ok(result)
}
fn primary_text(record: &Record) -> &str {
    ["content", "description", "title", "name", "rationale"]
        .into_iter()
        .find_map(|key| record.get(key).and_then(Value::as_str))
        .unwrap_or("")
}
fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
async fn rebuild(dir: &Path, db: &Path) -> anyhow::Result<turso::Database> {
    fs::create_dir_all(dir)?;
    let source = dir
        .parent()
        .context("expertise directory has no parent")?
        .join(".index-source.jsonl");
    let indexed: Vec<index::SourceRecord> = read_all(dir)?
        .into_iter()
        .enumerate()
        .map(|(i, (domain, mut record))| {
            let obj = record
                .as_object_mut()
                .context("upstream record must be an object")?;
            obj.insert("domain".into(), Value::String(domain));
            Ok(index::SourceRecord {
                id: record_id(&record)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("missing-id-{i}")),
                content: serde_json::to_string(&record)?,
            })
        })
        .collect::<anyhow::Result<_>>()?;
    jsonl::atomic_write_jsonl(&source, &indexed)?;
    let result =
        index::rebuild_if_changed_with_schema_version(db, &[index::Source { path: source }], 1)
            .await;
    Ok(result?.0)
}
fn output<T: Serialize>(mode: OutputMode, data: T) -> anyhow::Result<()> {
    if matches!(mode, OutputMode::Robot | OutputMode::Json) {
        println!("{}", Envelope::success(data).to_json()?);
    } else {
        match mode {
            OutputMode::Table => {
                let value = serde_json::to_value(&data)?;
                match value {
                    Value::String(s) => println!("{s}"),
                    Value::Array(items) => {
                        let rows: Vec<Vec<String>> = items
                            .iter()
                            .map(|item| {
                                vec![
                                    item.get("id")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_owned(),
                                    item.get("type")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_owned(),
                                    searchable(item).trim().to_owned(),
                                ]
                            })
                            .collect();
                        println!("{}", ui::table(&["ID", "TYPE", "DETAILS"], &rows));
                    }
                    Value::Object(object) => {
                        let rows: Vec<Vec<String>> = object
                            .into_iter()
                            .map(|(key, value)| {
                                vec![
                                    if value == Value::Bool(true)
                                        && matches!(key.as_str(), "valid" | "initialized")
                                    {
                                        format!("{} {key}", Icon::Ok)
                                    } else {
                                        key
                                    },
                                    value
                                        .as_str()
                                        .map(str::to_owned)
                                        .unwrap_or_else(|| value.to_string()),
                                ]
                            })
                            .collect();
                        println!("{}", ui::table(&["FIELD", "VALUE"], &rows));
                    }
                    other => println!("{other}"),
                }
            }
            OutputMode::Toon => println!("{}", Envelope::success(data).serialize(mode)?),
            OutputMode::Robot | OutputMode::Json => unreachable!(),
        }
    }
    Ok(())
}
fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
fn searchable(record: &Value) -> String {
    fn collect(value: &Value, out: &mut String) {
        match value {
            Value::String(s) => {
                out.push_str(s);
                out.push(' ');
            }
            Value::Array(values) => values.iter().for_each(|v| collect(v, out)),
            Value::Object(values) => values.values().for_each(|v| collect(v, out)),
            _ => {}
        }
    }
    let mut out = String::new();
    collect(record, &mut out);
    out
}
fn split_values(values: Vec<String>) -> Vec<String> {
    values
        .into_iter()
        .flat_map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}
fn resolve_id(records: &[(String, Record)], input: &str) -> anyhow::Result<String> {
    if records
        .iter()
        .any(|(_, record)| record_id(record) == Some(input))
    {
        return Ok(input.to_owned());
    }
    let matches: Vec<&str> = records
        .iter()
        .filter_map(|(_, record)| record_id(record))
        .filter(|id| {
            *id == input
                || id.starts_with(input)
                || id
                    .strip_prefix("mx-")
                    .is_some_and(|bare| bare.starts_with(input))
        })
        .collect();
    match matches.as_slice() {
        [id] => Ok((*id).to_owned()),
        [] => bail!("record not found: {input}"),
        _ => bail!("ambiguous record ID: {input}"),
    }
}
fn make_record(
    kind: &str,
    classification: Classification,
    options: RecordOptions,
) -> anyhow::Result<Record> {
    let mut record = Map::new();
    record.insert("type".into(), Value::String(kind.to_owned()));
    record.insert(
        "classification".into(),
        Value::String(classification.to_string()),
    );
    record.insert("recorded_at".into(), Value::String(now()));
    record.insert("authority".into(), Value::String(options.authority));
    record.insert("provenance".into(), Value::String(options.provenance));
    record.insert("retracted_by".into(), Value::Null);
    record.insert("helpful_count".into(), serde_json::json!(0.0));
    record.insert("harmful_count".into(), serde_json::json!(0.0));
    if let Some(condition) = options.revive_when {
        if condition
            .strip_prefix("path_exists:")
            .is_none_or(str::is_empty)
        {
            bail!("invalid revival condition; expected path_exists:<path>");
        }
        record.insert("revive_when".into(), Value::String(condition));
    }
    if let Some(days) = options.shelf_life_days {
        record.insert("shelf_life_days".into(), serde_json::json!(days));
    }
    if let Some(command) = options.command {
        record.insert("command".into(), Value::String(command));
    }
    if let Some(files) = &options.files {
        record.insert(
            "files".into(),
            serde_json::to_value(split_values(vec![files.clone()]))?,
        );
    }
    match kind {
        "convention" | "gotcha" | "anti-pattern" => {
            record.insert(
                "content".into(),
                Value::String(
                    options
                        .content
                        .context("convention needs positional content")?,
                ),
            );
        }
        "pattern" | "reference" | "guide" => {
            record.insert(
                "name".into(),
                Value::String(options.name.context("record needs --name")?),
            );
            record.insert(
                "description".into(),
                Value::String(
                    options
                        .description
                        .or(options.content)
                        .context("record needs --description")?,
                ),
            );
            if matches!(kind, "pattern" | "reference")
                && let Some(files) = &options.files
            {
                record.insert(
                    "files".into(),
                    Value::Array(
                        files
                            .split(',')
                            .map(str::trim)
                            .filter(|file| !file.is_empty())
                            .map(|file| Value::String(file.to_owned()))
                            .collect(),
                    ),
                );
            }
        }
        "failure" => {
            record.insert(
                "description".into(),
                Value::String(
                    options
                        .description
                        .or(options.content)
                        .context("failure needs --description")?,
                ),
            );
            record.insert(
                "resolution".into(),
                Value::String(options.resolution.context("failure needs --resolution")?),
            );
        }
        "decision" => {
            record.insert(
                "title".into(),
                Value::String(options.title.context("decision needs --title")?),
            );
            record.insert(
                "rationale".into(),
                Value::String(options.rationale.context("decision needs --rationale")?),
            );
            if let Some(date) = &options.date {
                record.insert("date".into(), Value::String(date.clone()));
            }
        }
        _ => bail!("unsupported built-in type: {kind}"),
    }
    let tags: Vec<String> = options
        .tags
        .into_iter()
        .flat_map(|tag| {
            tag.split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    if !tags.is_empty() {
        record.insert("tags".into(), serde_json::to_value(tags)?);
    }
    if !options.relates_to.is_empty() {
        record.insert(
            "relates_to".into(),
            serde_json::to_value(split_values(options.relates_to))?,
        );
    }
    if !options.supersedes.is_empty() {
        record.insert(
            "supersedes".into(),
            serde_json::to_value(split_values(options.supersedes))?,
        );
    }
    if !options.dir_anchors.is_empty() {
        record.insert(
            "dir_anchors".into(),
            serde_json::to_value(options.dir_anchors)?,
        );
    }
    if let Some(owner) = options.owner {
        record.insert("owner".into(), Value::String(owner));
    }
    if let Some(status) = options.status {
        record.insert("status".into(), Value::String(status));
    }
    if !options.evidence.is_empty() {
        record.insert("evidence".into(), Value::Object(options.evidence));
    }
    Ok(Value::Object(record))
}

fn cli_command() -> clap::Command {
    ["robot", "format", "quiet"]
        .into_iter()
        .fold(Cli::command(), |cmd, name| {
            cmd.mut_arg(name, |arg| arg.global(true))
        })
}
#[tokio::main]
async fn main() -> std::process::ExitCode {
    let cli = match cli_command().try_get_matches() {
        Ok(matches) => match Cli::from_arg_matches(&matches) {
            Ok(cli) => cli,
            Err(e) => {
                let mode = OutputMode::for_stdout(std::env::args()).unwrap_or(OutputMode::Table);
                let quiet = std::env::args().any(|a| a == "--quiet" || a == "-q");
                if matches!(
                    mode,
                    OutputMode::Json | OutputMode::Robot | OutputMode::Toon
                ) {
                    if !quiet {
                        let _ = rhizome::output::emit_failure(
                            mode,
                            ErrorCode::Usage,
                            &e.to_string(),
                            false,
                        );
                    }
                } else if !quiet {
                    let _ = e.print();
                }
                return std::process::ExitCode::from(ExitCode::Usage as u8);
            }
        },
        Err(e) => {
            let code = if e.exit_code() == 0 {
                ExitCode::Success
            } else {
                ExitCode::Usage
            };
            let mode = OutputMode::for_stdout(std::env::args()).unwrap_or(OutputMode::Table);
            let quiet = std::env::args().any(|a| a == "--quiet" || a == "-q");
            if code != ExitCode::Success
                && matches!(
                    mode,
                    OutputMode::Json | OutputMode::Robot | OutputMode::Toon
                )
            {
                if !quiet {
                    let _ = rhizome::output::emit_failure(
                        mode,
                        ErrorCode::Usage,
                        &e.to_string(),
                        false,
                    );
                }
            } else if !quiet {
                let _ = e.print();
            }
            return std::process::ExitCode::from(code as u8);
        }
    };
    if let Command::Completions { shell } = &cli.command {
        if !cli.output.quiet {
            rhizome::completions::generate_completions(
                &mut cli_command(),
                *shell,
                &mut io::stdout().lock(),
            );
        }
        return std::process::ExitCode::SUCCESS;
    }
    if let Command::MergeDriver {
        base, ours, theirs, ..
    } = &cli.command
    {
        let res = (|| -> anyhow::Result<()> {
            let base_str = fs::read_to_string(base)?;
            let ours_str = fs::read_to_string(ours)?;
            let theirs_str = fs::read_to_string(theirs)?;
            let merged = rhizome::merge::merge_jsonl_3way(&base_str, &ours_str, &theirs_str)?;
            jsonl::atomic_write(ours, merged.as_bytes())?;
            Ok(())
        })();
        return match res {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                if !cli.output.quiet {
                    let _ = writeln!(io::stderr(), "{e:#}");
                }
                std::process::ExitCode::from(ExitCode::Conflict as u8)
            }
        };
    }
    let mode = cli.output.resolve();
    if matches!(cli.command, Command::Capabilities) {
        let report = from_clap("mulch", &cli_command());
        match format_capabilities(&report, mode) {
            Ok(out) => {
                if !cli.output.quiet {
                    println!("{out}");
                }
                return std::process::ExitCode::SUCCESS;
            }
            Err(e) => {
                if !cli.output.quiet {
                    let _ = rhizome::output::emit_failure(
                        mode,
                        ErrorCode::General,
                        &format!("{e:#}"),
                        false,
                    );
                }
                return std::process::ExitCode::from(ExitCode::General as u8);
            }
        }
    }
    let (records, db, lock) = match paths() {
        Ok(p) => p,
        Err(e) => {
            if !cli.output.quiet {
                if matches!(
                    mode,
                    OutputMode::Json | OutputMode::Robot | OutputMode::Toon
                ) {
                    let _ = rhizome::output::emit_failure(
                        mode,
                        ErrorCode::General,
                        &format!("{e:#}"),
                        false,
                    );
                } else {
                    let _ = writeln!(io::stderr(), "{e:#}");
                }
            }
            return std::process::ExitCode::from(ExitCode::General as u8);
        }
    };
    let result: anyhow::Result<Value> = async {
        match cli.command {
            Command::Completions { .. } | Command::Capabilities | Command::MergeDriver { .. } => {
                unreachable!()
            }
            Command::Init => {
                fs::create_dir_all(&records)?;
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let store = records.parent().context("missing store root")?;
                let config = store.join("mulch.config.yaml");
                if !config.exists() {
                    jsonl::atomic_write(&config, b"domains: []\n")?;
                }
                let readme = store.join("README.md");
                if !readme.exists() {
                    jsonl::atomic_write(
                        &readme,
                        b"# Mulch expertise\n\nRecords are stored as JSONL in `expertise/`.\n",
                    )?;
                }
                let attributes = store.join(".gitattributes");
                let attrs = if attributes.exists() {
                    fs::read_to_string(&attributes)?
                } else {
                    String::new()
                };
                if let Some(updated) = update_merge_attr(&attrs, "expertise/*.jsonl", true) {
                    jsonl::atomic_write(&attributes, updated.as_bytes())?;
                }
                let repo_root = store.parent().context("missing repository root")?;
                let root_attributes = repo_root.join(".gitattributes");
                if root_attributes.exists() {
                    let root_attrs = fs::read_to_string(&root_attributes)?;
                    if let Some(updated) =
                        update_merge_attr(&root_attrs, ".mulch/expertise/*.jsonl", false)
                    {
                        jsonl::atomic_write(&root_attributes, updated.as_bytes())?;
                    }
                }
                if is_git_work_tree(repo_root) {
                    let _ = std::process::Command::new("git")
                        .args([
                            "-C",
                            &repo_root.to_string_lossy(),
                            "config",
                            "merge.mulch-jsonl.name",
                            "mulch JSONL 3-way merge by row id",
                        ])
                        .status();
                    let _ = std::process::Command::new("git")
                        .args([
                            "-C",
                            &repo_root.to_string_lossy(),
                            "config",
                            "merge.mulch-jsonl.driver",
                            "mulch merge-driver %O %A %B %P",
                        ])
                        .status();
                }
                let gi = repo_root.join(".gitignore");
                let mut content = if gi.exists() {
                    fs::read_to_string(&gi)?
                } else {
                    String::new()
                };
                if !content.lines().any(|l| l.trim() == ".mulch/index.db*") {
                    if !content.is_empty() && !content.ends_with('\n') {
                        content.push('\n');
                    }
                    content.push_str(".mulch/index.db*\n");
                    jsonl::atomic_write(&gi, content.as_bytes())?;
                }
                Ok(serde_json::json!({"initialized":true}))
            }
            Command::Add { domain } => {
                let path = domain_path(&records, &domain)?;
                fs::create_dir_all(&records)?;
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let mut config = read_config(&records)?;
                if !config.domains.contains(&domain) { config.domains.push(domain.clone()); config.domains.sort(); write_config(&records, &config)?; }
                if !path.exists() { write_records(&path, &[])?; }
                Ok(serde_json::json!({"domain":domain}))
            }
            Command::DeleteDomain { domain } => {
                let path = domain_path(&records, &domain)?;
                fs::create_dir_all(&records)?;
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let mut config = read_config(&records)?;
                if !path.exists() && !config.domains.contains(&domain) { bail!("domain not found: {domain}"); }
                if path.exists() { fs::remove_file(path)?; }
                config.domains.retain(|d| d != &domain);
                write_config(&records, &config)?;
                Ok(serde_json::json!({"deleted_domain":domain}))
            }
            Command::Status => {
                let _guard = FileLock::acquire(&lock, LockMode::Shared, Duration::from_secs(5))?;
                let all = read_all(&records)?;
                let mut domains = read_config(&records)?.domains;
                for (domain, _) in &all { if !domains.contains(domain) { domains.push(domain.clone()); } }
                domains.sort();
                Ok(serde_json::json!({"domains":domains,"records":all.len()}))
            }
            Command::Validate => {
                let _guard = FileLock::acquire(&lock, LockMode::Shared, Duration::from_secs(5))?;
                validate_records(&records)
            }
            Command::Learn { since } => {
                let root = repository_root()?;
                let files = changed_files(&root, &since)?;
                let all = read_all(&records)?;
                let mut matches = std::collections::BTreeMap::<String, Vec<String>>::new();
                let mut matched = std::collections::HashSet::new();
                for (domain, record) in all {
                    let anchors: Vec<String> = record.get("files").and_then(Value::as_array).map(|values| values.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
                    for file in &files {
                        if anchors.iter().any(|anchor| file == anchor || file.ends_with(&format!("/{anchor}")) || anchor.ends_with(&format!("/{file}"))) {
                            let domain_files = matches.entry(domain.clone()).or_default();
                            if !domain_files.contains(file) { domain_files.push(file.clone()); }
                            matched.insert(file.clone());
                        }
                    }
                }
                let mut suggestions: Vec<Value> = matches.into_iter().map(|(domain, files)| serde_json::json!({"domain":domain,"matchCount":files.len(),"files":files})).collect();
                suggestions.sort_by(|a,b| b["matchCount"].as_u64().cmp(&a["matchCount"].as_u64()).then_with(|| a["domain"].as_str().cmp(&b["domain"].as_str())));
                let unmatched: Vec<_> = files.iter().filter(|file| !matched.contains(*file)).cloned().collect();
                Ok(serde_json::json!({"changedFiles":files,"suggestedDomains":suggestions,"unmatchedFiles":unmatched}))
            }
            Command::Sync { message, validate } => {
                let root = repository_root()?;
                sync_mulch(&root, &records, validate, message.as_deref())
            }
            Command::Edit { id, content, description, name, status } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                if content.is_none() && description.is_none() && name.is_none() && status.is_none() { bail!("edit requires at least one field"); }
                update_record(&records, &id, |record| {
                    let obj = record.as_object_mut().context("record must be an object")?;
                    for (key, value) in [("content",content),("description",description),("name",name),("status",status)] { if let Some(value) = value { obj.insert(key.into(),Value::String(value)); } }
                    Ok(())
                })
            }
            Command::Outcome { id, outcome, signal, reason } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                update_record(&records, &id, |record| {
                    let obj = record.as_object_mut().context("record must be an object")?;
                    if let Some(signal) = signal {
                        let current = chrono::Utc::now();
                        let elapsed = obj.get("outcome_updated_at").and_then(Value::as_str)
                            .map(chrono::DateTime::parse_from_rfc3339).transpose()?
                            .map(|date| (current.signed_duration_since(date).num_seconds().max(0) as f64) / (90.0 * 86400.0)).unwrap_or(0.0);
                        let decay = 0.5_f64.powf(elapsed);
                        for key in ["helpful_count", "harmful_count"] {
                            let count = obj.get(key).and_then(Value::as_f64).unwrap_or(0.0) * decay;
                            let increment = if key == format!("{signal}_count") { if signal == "harmful" { 4.0 } else { 1.0 } } else { 0.0 };
                            obj.insert(key.into(), serde_json::json!(count + increment));
                        }
                        obj.insert("outcome_updated_at".into(), Value::String(current.to_rfc3339()));
                        if let Some(reason) = reason { obj.insert("outcome_reason".into(), Value::String(reason)); }
                    } else {
                        let outcome = outcome.context("provide --signal or a legacy outcome")?;
                        let outcomes = obj.entry("outcomes").or_insert_with(|| Value::Array(Vec::new()));
                        outcomes.as_array_mut().context("outcomes must be an array")?.push(Value::String(outcome));
                    }
                    Ok(())
                })
            }
            Command::Promote { id } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                update_record(&records, &id, |record| {
                    let obj = record.as_object_mut().context("record must be an object")?;
                    if obj.get("authority").and_then(Value::as_str).unwrap_or("candidate") != "candidate" { bail!("only candidates can be promoted"); }
                    obj.insert("authority".into(), Value::String("canonical".into()));
                    Ok(())
                })
            }
            Command::Recall { path, budget_tokens } => {
                let _guard = FileLock::acquire(&lock, LockMode::Shared, Duration::from_secs(5))?;
                let all = read_all(&records)?;
                let superseded = superseded_ids(&all);
                let mut found: Vec<_> = all.into_iter().filter(|(_, r)| !stale(r, &superseded) && matches!(r.get("type").and_then(Value::as_str), Some("convention" | "gotcha" | "failure" | "anti-pattern")) && matches_path(r, &path)).collect();
                found.sort_by_key(|(_, r)| std::cmp::Reverse(authority_rank(r)));
                let mut used = 0;
                let mut result = Vec::new();
                for (_, record) in found {
                    let cost = serde_json::to_string(&record)?.chars().count().div_ceil(4);
                    if budget_tokens.is_some_and(|budget| used + cost > budget) { continue; }
                    used += cost; result.push(record);
                }
                Ok(serde_json::json!(result))
            }
            Command::Preflight { cmd } => {
                if cmd.trim().is_empty() { bail!("command must not be empty"); }
                let _guard = FileLock::acquire(&lock, LockMode::Shared, Duration::from_secs(5))?;
                let all = read_all(&records)?;
                let superseded = superseded_ids(&all);
                let found: Vec<_> = all.into_iter().filter(|(_, r)| !stale(r, &superseded) && matches!(r.get("type").and_then(Value::as_str), Some("failure" | "anti-pattern")) && (r.get("command").and_then(Value::as_str).is_some_and(|pattern| glob::Pattern::new(pattern).is_ok_and(|p| p.matches(&cmd)) || cmd.contains(pattern)) || searchable(r).to_lowercase().contains(&cmd.to_lowercase()))).map(|(_, r)| r).collect();
                Ok(serde_json::json!(found))
            }
            Command::Stale => {
                let _guard = FileLock::acquire(&lock, LockMode::Shared, Duration::from_secs(5))?;
                let root = records.parent().and_then(Path::parent).context("missing repository root")?;
                let mut found = Vec::new();
                for (_, record) in read_all(&records)? {
                    let mut reasons = Vec::new();
                    for anchor in anchors(&record) {
                        let path = root.join(anchor);
                        let exists = if anchor.contains(['*', '?', '[']) { glob::glob(&path.to_string_lossy())?.any(|entry| entry.is_ok()) } else { path.exists() };
                        if !exists { reasons.push(format!("missing anchor: {anchor}")); }
                    }
                    if let (Some(days), Some(date)) = (record.get("shelf_life_days").and_then(Value::as_u64), record.get("recorded_at").and_then(Value::as_str)) {
                        let date = chrono::DateTime::parse_from_rfc3339(date)?;
                        if chrono::Utc::now().signed_duration_since(date).num_seconds() >= (days as i64).saturating_mul(86400) { reasons.push("expired shelf life".to_owned()); }
                    }
                    if !reasons.is_empty() { found.push(serde_json::json!({"record": record, "reasons": reasons})); }
                }
                Ok(serde_json::json!(found))
            }
            Command::Tripwire { command: TripwireCommand::Check } => {
                let _guard = FileLock::acquire(&lock, LockMode::Shared, Duration::from_secs(5))?;
                let root = records.parent().and_then(Path::parent).context("missing repository root")?;
                let found: Vec<_> = read_all(&records)?.into_iter().filter_map(|(_, record)| {
                    let path = record.get("revive_when")?.as_str()?.strip_prefix("path_exists:")?;
                    if root.join(path).exists() { Some(record) } else { None }
                }).collect();
                Ok(serde_json::json!(found))
            }
            Command::Archive { ids } => {
                if ids.is_empty() { bail!("archive requires at least one record ID"); }
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let all = read_all(&records)?;
                let wanted = ids.iter().map(|id| resolve_id(&all, id)).collect::<anyhow::Result<std::collections::HashSet<_>>>()?;
                let archive = records.parent().context("missing store root")?.join("archive");
                fs::create_dir_all(&archive)?;
                let domains: std::collections::BTreeSet<_> = all.iter().filter(|(_,r)| record_id(r).is_some_and(|id| wanted.contains(id))).map(|(domain,_)| domain.clone()).collect();
                for domain in domains {
                    let path = domain_path(&records, &domain)?;
                    let mut source = read_records(&path)?;
                    let archive_path = domain_path(&archive, &domain)?;
                    let mut archived = read_records(&archive_path)?;
                    archived.extend(source.iter().filter(|r| record_id(r).is_some_and(|id| wanted.contains(id))).cloned());
                    write_records(&archive_path, &archived)?;
                    source.retain(|r| !record_id(r).is_some_and(|id| wanted.contains(id)));
                    write_records(&path, &source)?;
                }
                Ok(serde_json::json!({"archived":wanted.len()}))
            }
            Command::Prune { hard, dry_run } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let archive = records.parent().context("missing store root")?.join("archive");
                let all = read_all(&records)?;
                let superseded = superseded_ids(&all);
                let domains: std::collections::BTreeSet<_> = all.iter().filter(|(_, r)| stale(r, &superseded)).map(|(d, _)| d.clone()).collect();
                let archived_count = if hard { read_all(&archive)?.len() } else { 0 };
                let count = all.iter().filter(|(_, r)| stale(r, &superseded)).count() + archived_count;
                if !dry_run {
                    if hard && archive.exists() {
                        for entry in fs::read_dir(&archive)? {
                            let path = entry?.path();
                            if path.extension().is_some_and(|ext| ext == "jsonl") { fs::remove_file(path)?; }
                        }
                    }
                    for domain in domains {
                        let path = domain_path(&records, &domain)?;
                        let mut source = read_records(&path)?;
                        if !hard {
                            fs::create_dir_all(&archive)?;
                            let archive_path = domain_path(&archive, &domain)?;
                            let mut archived = read_records(&archive_path)?;
                            for record in source.iter().filter(|r| stale(r, &superseded)) {
                                if archived.iter().any(|r| record_id(r).is_some() && record_id(r) == record_id(record)) { bail!("record already archived: {}", record_id(record).unwrap_or("")); }
                                archived.push(record.clone());
                            }
                            write_records(&archive_path, &archived)?;
                        }
                        source.retain(|r| !stale(r, &superseded));
                        write_records(&path, &source)?;
                    }
                }
                Ok(serde_json::json!({"pruned":count,"hard":hard,"dry_run":dry_run}))
            }
            Command::Restore { id } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let archive = records.parent().context("missing store root")?.join("archive");
                let all = read_all(&archive)?;
                let id = resolve_id(&all, &id)?;
                let (domain, record) = all.iter().find(|(_, r)| record_id(r) == Some(&id)).context("record not found")?;
                if read_all(&records)?.iter().any(|(_, r)| record_id(r) == Some(&id)) { bail!("record already exists: {id}"); }
                fs::create_dir_all(&records)?;
                let path = domain_path(&records, domain)?;
                let mut active = read_records(&path)?;
                active.push(record.clone());
                write_records(&path, &active)?;
                let archive_path = domain_path(&archive, domain)?;
                let mut archived = read_records(&archive_path)?;
                archived.retain(|r| record_id(r) != Some(&id));
                write_records(&archive_path, &archived)?;
                Ok(serde_json::json!({"restored":id,"domain":domain}))
            }
            Command::Compact => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let all = read_all(&records)?;
                let domains: std::collections::BTreeSet<_> = all.iter().map(|(domain,_)| domain.clone()).collect();
                let mut removed = 0;
                for domain in domains {
                    let path = domain_path(&records,&domain)?;
                    let mut list = read_records(&path)?;
                    let before = list.len();
                    let mut seen = std::collections::HashSet::new();
                    list.retain(|r| seen.insert(r.to_string()));
                    removed += before - list.len();
                    if list.len() != before { write_records(&path, &list)?; }
                }
                Ok(serde_json::json!({"removed":removed}))
            }
            Command::Search { text, domain } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let database = rebuild(&records, &db).await?;
                let conn = database.connect()?;
                let mut rows = conn
                    .query("SELECT content FROM records ORDER BY rowid", ())
                    .await?;
                let needle = text.to_lowercase();
                let mut found = Vec::new();
                while let Some(row) = rows.next().await? {
                    let value: Value = serde_json::from_str(&row.get::<String>(0)?)?;
                    if domain
                        .as_ref()
                        .is_some_and(|d| value.get("domain").and_then(Value::as_str) != Some(d))
                    {
                        continue;
                    }
                    if searchable(&value).to_lowercase().contains(&needle) {
                        found.push(value);
                    }
                }
                Ok(Value::Array(found))
            }
            Command::Doctor => {
                let store_root = records
                    .parent()
                    .context("expertise directory has no parent")?;
                let source = store_root.join(".index-source.jsonl");
                let sources = if source.exists() {
                    vec![index::Source { path: source }]
                } else {
                    Vec::new()
                };
                let report = rhizome::doctor::doctor(store_root, &lock, &db, &sources, 1).await?;
                let repo_root = store_root.parent().unwrap_or(store_root);
                let merge_strategy = check_merge_strategy(repo_root);
                Ok(serde_json::json!({
                    "store_root_exists": report.store_root_exists,
                    "lock_writable": report.lock_writable,
                    "index_fresh": report.index_fresh,
                    "schema_version": report.schema_version,
                    "merge_strategy": merge_strategy,
                }))
            }
            Command::Record {
                domain,
                content,
                authority, provenance, revive_when, shelf_life_days, command,
                r#type,
                classification,
                name,
                description,
                resolution,
                title,
                rationale,
                date,
                files,
                tags,
                relates_to,
                supersedes,
                dir_anchors,
                owner,
                status,
                evidence_commit,
                evidence_date,
                evidence_issue,
                evidence_file,
                evidence_bead,
                evidence_seeds,
                evidence_gh,
                evidence_linear,
            } => {
                let path = domain_path(&records, &domain)?;
                fs::create_dir_all(&records)?;
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let mut rs = read_records(&path)?;
                let mut record = make_record(
                    &r#type,
                    classification,
                    RecordOptions {
                        content,
                        authority, provenance, revive_when, shelf_life_days, command,
                        name,
                        description,
                        resolution,
                        title,
                        rationale,
                        date,
                        files,
                        tags,
                        relates_to,
                        supersedes,
                        dir_anchors,
                        owner,
                        status,
                        evidence: [
                            ("commit", evidence_commit),
                            ("date", evidence_date),
                            ("issue", evidence_issue),
                            ("file", evidence_file),
                            ("bead", evidence_bead),
                            ("seeds", evidence_seeds),
                            ("gh", evidence_gh),
                            ("linear", evidence_linear),
                        ]
                        .into_iter()
                        .filter_map(|(key, value)| {
                            value.map(|value| (key.to_owned(), Value::String(value)))
                        })
                        .collect(),
                    },
                )?;
                let object = record.as_object_mut().context("record must be an object")?;
                let mut content = object.clone();
                content.remove("recorded_at");
                let hash =
                    blake3::hash(serde_json::to_string(&(domain.as_str(), content))?.as_bytes());
                let id = format!("mx-{}", &hash.to_hex().as_str()[..6]);
                if let Some((existing_domain, existing)) = read_all(&records)?
                    .into_iter()
                    .find(|(_, existing)| record_id(existing) == Some(id.as_str()))
                {
                    let mut existing_content = existing.clone();
                    if let Some(obj) = existing_content.as_object_mut() {
                        for key in [
                            "id",
                            "recorded_at",
                            "helpful_count",
                            "unhelpful_count",
                            "outcome_updated_at",
                            "outcomes",
                            "updated_at",
                        ] {
                            obj.remove(key);
                        }
                    }
                    let mut new_content = record.clone();
                    if let Some(obj) = new_content.as_object_mut() {
                        for key in [
                            "recorded_at",
                            "helpful_count",
                            "unhelpful_count",
                            "outcome_updated_at",
                            "outcomes",
                            "updated_at",
                        ] {
                            obj.remove(key);
                        }
                    }
                    if existing_domain == domain && existing_content == new_content {
                        return Ok(existing);
                    }
                    bail!("record ID collision: {id}");
                }
                record
                    .as_object_mut()
                    .unwrap()
                    .insert("id".into(), Value::String(id));
                rs.push(record.clone());
                fs::create_dir_all(&records)?;
                write_records(&path, &rs)?;
                Ok(record)
            }
            Command::Query {
                text,
                domain,
                r#type,
                tag,
            } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let database = rebuild(&records, &db).await?;
                let conn = database.connect()?;
                let mut rows = conn
                    .query("SELECT content FROM records ORDER BY rowid", ())
                    .await?;
                let mut found = Vec::new();
                while let Some(row) = rows.next().await? {
                    let value: Value = serde_json::from_str(&row.get::<String>(0)?)?;
                    if domain
                        .as_ref()
                        .is_some_and(|d| value.get("domain").and_then(Value::as_str) != Some(d))
                        || r#type
                            .as_ref()
                            .is_some_and(|t| value.get("type").and_then(Value::as_str) != Some(t))
                        || tag.as_ref().is_some_and(|t| {
                            !value
                                .get("tags")
                                .and_then(Value::as_array)
                                .is_some_and(|tags| tags.iter().any(|v| v.as_str() == Some(t)))
                        })
                        || text.as_ref().is_some_and(|q| {
                            !searchable(&value)
                                .to_lowercase()
                                .contains(&q.to_lowercase())
                        })
                    {
                        continue;
                    }
                    found.push(value);
                }
                Ok(serde_json::to_value(found)?)
            }
            Command::Prime { domain, budget, files, render, all } => {
                let _guard = FileLock::acquire(&lock, LockMode::Shared, Duration::from_secs(5))?;
                let records_all = read_all(&records)?;
                let superseded = superseded_ids(&records_all);
                let mut candidates: Vec<_> = records_all.into_iter().filter(|(d, r)| (all || !stale(r, &superseded)) && domain.as_ref().is_none_or(|wanted| wanted == d)).collect();
                candidates.sort_by(|(da, a), (db, b)| {
                    let rank = |record: &Record| {
                        let class = match record.get("classification").and_then(Value::as_str) { Some("foundational") => 2, Some("tactical") => 1, _ => 0 };
                        let matches = record.get("files").and_then(Value::as_array).map(|anchors| files.iter().filter(|file| anchors.iter().filter_map(Value::as_str).any(|anchor| file.starts_with(anchor) || anchor == file.as_str())).count()).unwrap_or(0);
                        (authority_rank(record), matches, class)
                    };
                    rank(b).cmp(&rank(a)).then_with(|| da.cmp(db)).then_with(|| record_id(a).cmp(&record_id(b)))
                });
                let mut lines = Vec::new();
                let mut used = 0;
                for (domain, record) in candidates {
                    let id = record_id(&record).unwrap_or("");
                    let kind = record.get("type").and_then(Value::as_str).unwrap_or("record");
                    let text = primary_text(&record);
                    let marker = if stale(&record, &superseded) { if record.get("status").and_then(Value::as_str) == Some("deprecated") { " [deprecated]" } else { " [superseded]" } } else { "" };
                    let line = match render {
                        Render::Markdown => format!("- **{id}** [{domain}/{kind}] {text}"),
                        Render::Compact => format!("{id} {text}"),
                        Render::Plain => format!("[{domain}/{kind}] {text}"),
                        Render::Ids => id.to_owned(),
                        Render::Xml => format!("<record id=\"{}\" domain=\"{}\" type=\"{}\">{}</record>", escape_xml(id), escape_xml(&domain), escape_xml(kind), escape_xml(text)),
                    };
                    let candidate = if authority_rank(&record) == 0 && !matches!(render, Render::Ids) { " [candidate]" } else { "" };
                    let line = format!("{line}{candidate}{marker}");
                    let cost = (line.chars().count() + 1).div_ceil(4);
                    if budget.is_some_and(|budget| used + cost > budget) { continue; }
                    used += cost;
                    lines.push(line);
                }
                Ok(Value::String(lines.join("\n")))
            }
            Command::Show { ids } => {
                let all = read_all(&records)?;
                let mut found = Vec::new();
                for id in ids {
                    let resolved = resolve_id(&all, &id)?;
                    found.push(
                        all.iter()
                            .find(|(_, record)| record_id(record) == Some(resolved.as_str()))
                            .unwrap()
                            .1
                            .clone(),
                    );
                }
                if found.len() == 1 {
                    Ok(found.remove(0))
                } else {
                    Ok(Value::Array(found))
                }
            }
            Command::Delete { id } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let all = read_all(&records)?;
                let id = resolve_id(&all, &id)?;
                let mut deleted = false;
                for (domain, mut rs) in all.into_iter().fold(
                    std::collections::BTreeMap::<String, Vec<Record>>::new(),
                    |mut acc, (d, r)| {
                        acc.entry(d).or_default().push(r);
                        acc
                    },
                ) {
                    let before = rs.len();
                    rs.retain(|r| record_id(r) != Some(&id));
                    if rs.len() != before {
                        write_records(&domain_path(&records, &domain)?, &rs)?;
                        deleted = true;
                    }
                }
                if !deleted {
                    bail!("record not found");
                }
                Ok(serde_json::json!({"deleted":id}))
            }
        }
    }
    .await;
    match result {
        Ok(data) => {
            if cli.output.quiet {
                return std::process::ExitCode::SUCCESS;
            }
            match output(mode, data) {
                Ok(()) => std::process::ExitCode::SUCCESS,
                Err(e) => {
                    let _ = writeln!(io::stderr(), "{e:#}");
                    std::process::ExitCode::from(ExitCode::General as u8)
                }
            }
        }
        Err(e) => {
            let is_not_found = e.to_string().contains("not found");
            if !cli.output.quiet {
                if matches!(
                    mode,
                    OutputMode::Json | OutputMode::Robot | OutputMode::Toon
                ) {
                    let _ = rhizome::output::emit_failure(
                        mode,
                        if is_not_found {
                            ErrorCode::NotFound
                        } else {
                            ErrorCode::General
                        },
                        &format!("{e:#}"),
                        false,
                    );
                } else {
                    let _ = writeln!(
                        io::stderr(),
                        "{}",
                        ui::diagnostic(
                            DiagnosticLevel::Error,
                            &format!("{e:#}"),
                            Style::for_stdout()
                        )
                    );
                }
            }
            let code = if is_not_found {
                ExitCode::NotFound
            } else {
                ExitCode::General
            };
            std::process::ExitCode::from(code as u8)
        }
    }
}

fn update_merge_attr(content: &str, pattern: &str, add_if_missing: bool) -> Option<String> {
    let union_line = format!("{pattern} merge=union");
    let target_line = format!("{pattern} merge=mulch-jsonl");
    let merge_prefix = format!("{pattern} merge=");

    let mut changed = false;
    let mut has_merge_attr = false;
    let mut lines: Vec<String> = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == union_line {
            lines.push(target_line.clone());
            changed = true;
            has_merge_attr = true;
        } else {
            if trimmed.starts_with(&merge_prefix) {
                has_merge_attr = true;
            }
            lines.push(line.to_string());
        }
    }
    if !has_merge_attr && add_if_missing {
        lines.push(target_line);
        changed = true;
    }
    if !changed {
        return None;
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    Some(out)
}

fn is_git_work_tree(repo_root: &Path) -> bool {
    std::process::Command::new("git")
        .args([
            "-C",
            &repo_root.to_string_lossy(),
            "rev-parse",
            "--is-inside-work-tree",
        ])
        .output()
        .is_ok_and(|out| {
            out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "true"
        })
}

fn git_output(root: &Path, args: &[&str]) -> anyhow::Result<std::process::Output> {
    std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .with_context(|| format!("failed to run git {}", args.join(" ")))
}

fn git_text(root: &Path, args: &[&str]) -> anyhow::Result<String> {
    let output = git_output(root, args)?;
    if !output.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn git_paths(root: &Path, args: &[&str]) -> anyhow::Result<Vec<String>> {
    let output = git_output(root, args)?;
    if !output.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .collect())
}

fn repository_root() -> anyhow::Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    let root = git_text(&cwd, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(root))
}

fn changed_files(root: &Path, since: &str) -> anyhow::Result<Vec<String>> {
    let output = git_output(
        root,
        &[
            "diff",
            "--name-only",
            "-z",
            "--diff-filter=ACDMRTUXB",
            "--end-of-options",
            since,
            "--",
        ],
    )?;
    if !output.status.success() {
        bail!(
            "git diff: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let mut files: Vec<_> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

fn sync_mulch(
    root: &Path,
    records: &Path,
    validate: bool,
    message: Option<&str>,
) -> anyhow::Result<Value> {
    let _guard = FileLock::acquire(
        &root.join(".mulch/.lock"),
        LockMode::Exclusive,
        Duration::from_secs(5),
    )?;
    if validate {
        validate_records(records)?;
    }
    let staged = git_paths(root, &["diff", "--cached", "--name-only", "-z"])?;
    let unrelated: Vec<_> = staged
        .iter()
        .filter(|path| *path != ".mulch" && !path.starts_with(".mulch/"))
        .collect();
    if !unrelated.is_empty() {
        bail!(
            "refusing to sync with unrelated staged paths: {}",
            unrelated
                .iter()
                .map(|path| path.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let status = git_output(
        root,
        &[
            "status",
            "--porcelain",
            "-z",
            "--",
            ".mulch/",
            ":(exclude).mulch/.lock",
            ":(exclude).mulch/index.db*",
            ":(exclude).mulch/.index-source.jsonl",
        ],
    )?;
    if !status.status.success() {
        bail!(
            "git status failed: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        );
    }
    if status.stdout.is_empty() {
        return Ok(
            serde_json::json!({"validated":validate,"committed":false,"message":"No .mulch/ changes to commit"}),
        );
    }
    let add = git_output(
        root,
        &[
            "add",
            "--",
            ".mulch/",
            ":(exclude).mulch/.lock",
            ":(exclude).mulch/index.db*",
            ":(exclude).mulch/.index-source.jsonl",
        ],
    )?;
    if !add.status.success() {
        bail!(
            "git add .mulch/: {}",
            String::from_utf8_lossy(&add.stderr).trim()
        );
    }
    let message = message.unwrap_or("mulch: update expertise");
    let commit = git_output(
        root,
        &[
            "commit",
            "-m",
            message,
            "--",
            ".mulch/",
            ":(exclude).mulch/.lock",
            ":(exclude).mulch/index.db*",
            ":(exclude).mulch/.index-source.jsonl",
        ],
    )?;
    if !commit.status.success() {
        bail!(
            "git commit: {}",
            String::from_utf8_lossy(&commit.stderr).trim()
        );
    }
    Ok(serde_json::json!({"validated":validate,"committed":true,"message":message}))
}

fn validate_records(records: &Path) -> anyhow::Result<Value> {
    let _config = read_config(records)?;
    let all = read_all(records)?;
    let mut ids = std::collections::HashSet::new();
    for (domain, record) in &all {
        domain_path(records, domain)?;
        let id = record_id(record).context("record missing ID")?;
        if !ids.insert(id) {
            bail!("duplicate record ID: {id}");
        }
        let kind = record
            .get("type")
            .and_then(Value::as_str)
            .context(format!("record {id} missing type"))?;
        let required: &[&str] = match kind {
            "convention" => &["content"],
            "pattern" | "reference" | "guide" => &["name", "description"],
            "failure" => &["description", "resolution"],
            "decision" => &["title", "rationale"],
            _ => &[],
        };
        for field in required {
            if record
                .get(*field)
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            {
                bail!("record {id} missing {field}");
            }
        }
    }
    Ok(serde_json::json!({"valid":true,"records":all.len()}))
}

fn check_merge_strategy(repo_root: &Path) -> serde_json::Value {
    if !is_git_work_tree(repo_root) {
        return serde_json::json!({
            "status": "not_git_repo",
        });
    }
    let attr = std::process::Command::new("git")
        .args([
            "-C",
            &repo_root.to_string_lossy(),
            "check-attr",
            "merge",
            "--",
            ".mulch/expertise/sample.jsonl",
        ])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| {
            let text = String::from_utf8_lossy(&out.stdout);
            text.lines()
                .next()
                .and_then(|line| line.rsplit_once(": merge: "))
                .map(|(_, val)| val.trim().to_string())
        });

    let driver = std::process::Command::new("git")
        .args([
            "-C",
            &repo_root.to_string_lossy(),
            "config",
            "--get",
            "merge.mulch-jsonl.driver",
        ])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    let status = match attr.as_deref() {
        Some("union") => "union",
        None | Some("unspecified") | Some("") => "missing",
        Some("mulch-jsonl") if driver.is_none() => "unregistered",
        Some(_) => "ok",
    };

    serde_json::json!({
        "status": status,
        "attr": attr,
        "driver": driver,
    })
}
