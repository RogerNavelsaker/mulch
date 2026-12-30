# mulch

Git-native structured expertise store. Durable records live in per-domain `.mulch/expertise/<domain>.jsonl` files using upstream `jayminwest/mulch` fields; `.mulch/index.db` is a disposable Turso index rebuilt from those records.

## Commands

```sh
mulch init
mulch record rust 'Return anyhow errors' --type convention --classification tactical --tag cli
mulch record rust --type pattern --name 'result-pattern' --description 'Use explicit results' --files 'src/main.rs,Cargo.toml'
mulch query 'errors' --domain rust --type convention --tag cli
mulch prime --domain rust
mulch show <id>
mulch delete <id>
mulch doctor
mulch completions <bash|zsh|fish|nushell|power-shell>
```

Pass `--format table|json|toon` (or `--json` / `--robot`), `--render`, or `--quiet` before or after a subcommand to control output formatting. Record objects retain upstream polymorphic fields, including `type`, `classification`, `recorded_at`, and each type's required fields.

New records default to candidate authority and agent provenance. Set `--authority` to `canonical`, `curated`, or `candidate` and `--provenance` to `human` or `agent` when recording; `mulch promote <id>` promotes a candidate. Prime orders canonical, curated, and candidate records in that order and labels candidates. Retracted records are excluded from normal prime, recall, and preflight output.

`mulch outcome <id> --signal helpful|harmful [--reason TEXT]` maintains exponentially decayed counts, with a 90-day half-life and a harmful signal weighted four times a helpful signal. Counts are decayed when the next signal is recorded; `outcome_updated_at` records the reference time.

Use `mulch recall --path 'src/*.rs' --budget-tokens 500` to select anchored conventions, gotchas, failures and anti-patterns; the budget estimates one token per four JSON characters. Add file anchors with `record --files` or `--dir-anchor`. For command advice, record a failure or anti-pattern with `--command 'cargo test*'` and use `mulch preflight --cmd 'cargo test --all'`. `mulch stale` reports missing anchors and records whose `--shelf-life-days` has expired. Add `--revive-when path_exists:<path>` to a record and use `mulch tripwire check` to list matching records without modifying them. Paths are relative to the repository root.
