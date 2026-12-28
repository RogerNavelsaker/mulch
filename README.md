# mulch

Git-native structured expertise store. Durable records live in `.mulch/records.jsonl`; `.mulch/index.db` is a disposable Turso index rebuilt from those records.

## Commands

```sh
ml init
ml record rust --type convention --title 'Use anyhow' --body 'Return anyhow errors' --tag cli
ml query 'errors' --domain rust --type convention --tag cli
ml prime --domain rust
ml show <id>
ml delete <id>
```

Pass `--json` before or after a subcommand for a stable JSON envelope.
