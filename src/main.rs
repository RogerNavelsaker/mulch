use anyhow::{Context, bail};
use clap::{Parser, Subcommand, ValueEnum};
use rhizome::{
    index, jsonl,
    lock::{FileLock, LockMode},
    output::Envelope,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Parser)]
#[command(name = "ml", about = "Git-native structured expertise store")]
struct Cli {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    Init,
    Record {
        domain: String,
        #[arg(long, value_enum)]
        r#type: RecordType,
        #[arg(long)]
        title: String,
        #[arg(long)]
        body: String,
        #[arg(long = "tag")]
        tags: Vec<String>,
    },
    Query {
        text: Option<String>,
        #[arg(long)]
        domain: Option<String>,
        #[arg(long, value_enum)]
        r#type: Option<RecordType>,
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
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ValueEnum, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum RecordType {
    Convention,
    Pattern,
    Decision,
    Lesson,
}
impl std::fmt::Display for RecordType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            serde_json::to_value(self).unwrap().as_str().unwrap()
        )
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Record {
    id: String,
    domain: String,
    #[serde(rename = "type")]
    kind: RecordType,
    title: String,
    body: String,
    tags: Vec<String>,
    created_at: String,
}

fn paths() -> (PathBuf, PathBuf, PathBuf) {
    let root = PathBuf::from(".mulch");
    (
        root.join("records.jsonl"),
        root.join("index.db"),
        root.join(".lock"),
    )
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
async fn rebuild(records: &Path, db: &Path) -> anyhow::Result<turso::Database> {
    if !records.exists() {
        fs::create_dir_all(records.parent().unwrap())?;
        fs::File::create(records)?;
    }
    let source = records.parent().unwrap().join(".index-source.jsonl");
    let indexed: Vec<index::SourceRecord> = read_records(records)?
        .into_iter()
        .map(|record| {
            Ok(index::SourceRecord {
                id: record.id.clone(),
                content: serde_json::to_string(&record)?,
            })
        })
        .collect::<anyhow::Result<_>>()?;
    jsonl::atomic_write_jsonl(&source, &indexed)?;
    let result = index::rebuild(
        db,
        &[index::Source {
            path: source.clone(),
        }],
    )
    .await;
    let _ = fs::remove_file(source);
    Ok(result?)
}
fn output<T: Serialize>(json: bool, data: T) -> anyhow::Result<()> {
    if json {
        println!("{}", Envelope::success(data).to_json()?);
    } else if let Some(s) = serde_json::to_value(&data)?.as_str() {
        println!("{s}");
    } else {
        println!("{}", serde_json::to_string_pretty(&data)?);
    }
    Ok(())
}
fn now() -> String {
    format!(
        "{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    )
}
fn id() -> String {
    format!(
        "{:x}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let (records, db, lock) = paths();
    let result: anyhow::Result<serde_json::Value> = async {
        match cli.command {
            Command::Init => {
                fs::create_dir_all(".mulch")?;
                if !records.exists() {
                    fs::File::create(&records)?;
                }
                let gi = Path::new(".gitignore");
                let mut content = if gi.exists() {
                    fs::read_to_string(gi)?
                } else {
                    String::new()
                };
                if !content.lines().any(|l| l.trim() == ".mulch/index.db*") {
                    if !content.is_empty() && !content.ends_with('\n') {
                        content.push('\n')
                    }
                    content.push_str(".mulch/index.db*\n");
                    fs::write(gi, content)?;
                }
                Ok(serde_json::json!({"initialized":true}))
            }
            Command::Record {
                domain,
                r#type,
                title,
                body,
                tags,
            } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let mut rs = read_records(&records)?;
                let record = Record {
                    id: id(),
                    domain,
                    kind: r#type,
                    title,
                    body,
                    tags,
                    created_at: now(),
                };
                rs.push(record.clone());
                write_records(&records, &rs)?;
                Ok(serde_json::to_value(record)?)
            }
            Command::Query {
                text,
                domain,
                r#type,
                tag,
            } => {
                let database = rebuild(&records, &db).await?;
                let conn = database.connect()?;
                let mut rows = conn
                    .query("SELECT id,content FROM records ORDER BY rowid", ())
                    .await?;
                let mut found = Vec::new();
                while let Some(row) = rows.next().await? {
                    let value: Record = serde_json::from_str(&row.get::<String>(1)?)?;
                    if domain.as_ref().is_some_and(|x| &value.domain != x)
                        || r#type.is_some_and(|x| value.kind != x)
                        || tag.as_ref().is_some_and(|x| !value.tags.contains(x))
                    {
                        continue;
                    }
                    if text.as_ref().is_some_and(|q| {
                        let q = q.to_lowercase();
                        !format!("{} {} {}", value.title, value.body, value.domain)
                            .to_lowercase()
                            .contains(&q)
                    }) {
                        continue;
                    }
                    found.push(value);
                }
                Ok(serde_json::to_value(found)?)
            }
            Command::Prime { domain } => {
                let rs = read_records(&records)?;
                let mut lines = Vec::new();
                for r in rs
                    .iter()
                    .filter(|r| domain.as_ref().is_none_or(|d| &r.domain == d))
                {
                    lines.push(format!(
                        "[{}] {} — {}: {}",
                        r.kind, r.domain, r.title, r.body
                    ));
                }
                Ok(serde_json::json!(lines.join("\n")))
            }
            Command::Show { id } => {
                let r = read_records(&records)?
                    .into_iter()
                    .find(|r| r.id == id)
                    .context("record not found")?;
                Ok(serde_json::to_value(r)?)
            }
            Command::Delete { id } => {
                let _guard = FileLock::acquire(&lock, LockMode::Exclusive, Duration::from_secs(5))?;
                let mut rs = read_records(&records)?;
                let n = rs.len();
                rs.retain(|r| r.id != id);
                if rs.len() == n {
                    bail!("record not found")
                }
                write_records(&records, &rs)?;
                Ok(serde_json::json!({"deleted":id}))
            }
        }
    }
    .await;
    match result {
        Ok(data) => output(cli.json, data),
        Err(e) => {
            if cli.json {
                println!(
                    "{}",
                    Envelope::<serde_json::Value>::failure("error", e.to_string()).to_json()?
                );
            } else {
                let _ = writeln!(io::stderr(), "error: {e:#}");
            }
            std::process::exit(1)
        }
    }
}
