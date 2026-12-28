use anyhow::{Context, bail};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use rhizome::{
    index, jsonl,
    lock::{FileLock, LockMode},
    output::{Envelope, ExitCode, OutputMode},
    ui::{self, DiagnosticLevel, Style},
};
use serde::Serialize;
use serde_json::{Map, Value};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Parser)]
#[command(name = "mulch", about = "Git-native structured expertise store")]
struct Cli {
    #[arg(long, global = true, conflicts_with_all = ["json", "format"])]
    robot: bool,
    #[arg(long, global = true)]
    json: bool,
    #[arg(long, global = true, value_name = "MODE", conflicts_with = "json")]
    format: Option<String>,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum Command {
    Init,
    Doctor,
    Completions {
        shell: CompletionShell,
    },
    Record {
        domain: String,
        content: Option<String>,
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
        #[arg(long)]
        domain: Option<String>,
    },
    Show {
        id: String,
    },
    Delete {
        id: String,
    },
}
#[derive(Clone, Copy, Debug, ValueEnum)]
enum CompletionShell {
    Bash,
    Zsh,
    Fish,
    Nushell,
    PowerShell,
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
    let mut reader = jsonl::open_jsonl(path)?;
    let mut out = Vec::new();
    while let Some(r) = reader.read_next()? {
        out.push(r);
    }
    Ok(out)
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
    let result = index::rebuild_if_changed_with_schema_version(
        db,
        &[index::Source {
            path: source.clone(),
        }],
        1,
    )
    .await;
    let _ = fs::remove_file(source);
    Ok(result?.0)
}
fn output<T: Serialize>(mode: OutputMode, data: T) -> anyhow::Result<()> {
    if matches!(mode, OutputMode::Robot | OutputMode::Json) {
        println!("{}", Envelope::success(data).to_json()?);
    } else {
        match mode {
            OutputMode::Human => {
                if let Some(s) = serde_json::to_value(&data)?.as_str() {
                    println!("{s}");
                } else {
                    println!("{}", serde_json::to_string_pretty(&data)?);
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
fn id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("mx-{:08x}", nanos as u32)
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
    record.insert("id".into(), Value::String(id()));
    match kind {
        "convention" => {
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
            serde_json::to_value(options.relates_to)?,
        );
    }
    if !options.supersedes.is_empty() {
        record.insert(
            "supersedes".into(),
            serde_json::to_value(options.supersedes)?,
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

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if let Command::Completions { shell } = &cli.command {
        let shell = match shell {
            CompletionShell::Bash => rhizome::completions::CompletionShell::Bash,
            CompletionShell::Zsh => rhizome::completions::CompletionShell::Zsh,
            CompletionShell::Fish => rhizome::completions::CompletionShell::Fish,
            CompletionShell::Nushell => rhizome::completions::CompletionShell::Nushell,
            CompletionShell::PowerShell => rhizome::completions::CompletionShell::PowerShell,
        };
        rhizome::completions::generate_completions(
            &mut Cli::command(),
            shell,
            &mut io::stdout().lock(),
        );
        return Ok(());
    }
    let mode = match OutputMode::for_stdout(std::env::args().skip(1)) {
        Ok(mode) => mode,
        Err(message) => {
            eprintln!(
                "{}",
                ui::diagnostic(DiagnosticLevel::Error, &message, Style::for_stdout())
            );
            std::process::exit(ExitCode::Usage as i32);
        }
    };
    let (records, db, lock) = paths()?;
    let result: anyhow::Result<Value> = async {
        match cli.command {
            Command::Completions { .. } => unreachable!(),
            Command::Init => {
                fs::create_dir_all(&records)?;
                let gi = Path::new(".gitignore");
                let mut content = if gi.exists() {
                    fs::read_to_string(gi)?
                } else {
                    String::new()
                };
                if !content.lines().any(|l| l.trim() == ".mulch/index.db*") {
                    if !content.is_empty() && !content.ends_with('\n') {
                        content.push('\n');
                    }
                    content.push_str(".mulch/index.db*\n");
                    fs::write(gi, content)?;
                }
                Ok(serde_json::json!({"initialized":true}))
            }
            Command::Doctor => {
                let store_root = records
                    .parent()
                    .context("expertise directory has no parent")?;
                let sources = if records.exists() {
                    fs::read_dir(&records)?
                        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
                        .map(|path| index::Source { path })
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                let report = rhizome::doctor::doctor(store_root, &lock, &db, &sources, 1).await?;
                Ok(serde_json::json!({
                    "store_root_exists": report.store_root_exists,
                    "lock_writable": report.lock_writable,
                    "index_fresh": report.index_fresh,
                    "schema_version": report.schema_version,
                }))
            }
            Command::Record {
                domain,
                content,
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
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let mut rs = read_records(&path)?;
                let record = make_record(
                    &r#type,
                    classification,
                    RecordOptions {
                        content,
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
                let _guard = FileLock::acquire(&lock, LockMode::Shared, Duration::from_secs(5))?;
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
            Command::Prime { domain } => {
                let rs = read_all(&records)?;
                let lines: Vec<String> = rs
                    .iter()
                    .filter(|(d, _)| domain.as_ref().is_none_or(|wanted| wanted == d))
                    .map(|(d, r)| {
                        format!(
                            "[{}/{}] {}",
                            d,
                            r.get("type").and_then(Value::as_str).unwrap_or("record"),
                            searchable(r).trim()
                        )
                    })
                    .collect();
                Ok(Value::String(lines.join("\n")))
            }
            Command::Show { id } => {
                let r = read_all(&records)?
                    .into_iter()
                    .map(|(_, r)| r)
                    .find(|r| record_id(r) == Some(&id))
                    .context("record not found")?;
                Ok(r)
            }
            Command::Delete { id } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let mut deleted = false;
                for (domain, mut rs) in read_all(&records)?.into_iter().fold(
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
        Ok(data) => output(mode, data),
        Err(e) => {
            if matches!(mode, OutputMode::Json | OutputMode::Robot) {
                println!(
                    "{}",
                    Envelope::<Value>::failure("error", e.to_string()).to_json()?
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
            let code = if e.to_string().contains("record not found") {
                ExitCode::NotFound
            } else {
                ExitCode::General
            };
            std::process::exit(code as i32)
        }
    }
}
