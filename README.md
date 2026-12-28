# mulch

Git-native structured expertise store. Durable records live in per-domain `.mulch/expertise/<domain>.jsonl` files using upstream `jayminwest/mulch` fields; `.mulch/index.db` is a disposable Turso index rebuilt from those records.

## Commands

```sh
ml init
ml record rust 'Return anyhow errors' --type convention --classification tactical --tag cli
ml record rust --type pattern --name 'result-pattern' --description 'Use explicit results' --files 'src/main.rs,Cargo.toml'
ml query 'errors' --domain rust --type convention --tag cli
ml prime --domain rust
ml show <id>
ml delete <id>
```

Pass `--json` before or after a subcommand for a stable JSON envelope. Record objects retain upstream polymorphic fields, including `type`, `classification`, `recorded_at`, and each type's required fields.
