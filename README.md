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

Pass `--json` before or after a subcommand for a stable JSON envelope. Record objects retain upstream polymorphic fields, including `type`, `classification`, `recorded_at`, and each type's required fields.
