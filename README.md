# idf-next

A single Rust binary, `idf`, that drives ESP-IDF projects from one `idf.toml`.
SDKs, toolchains and Python are managed for you.

```sh
uv tool install idf-next   # or: cargo install --git https://github.com/EdwinZhanCN/idf-next (needs uv on PATH)
idf new blink -t esp32s3 && cd blink
idf run          # build, flash, monitor
```

Supports ESP-IDF 6.0 and later on macOS arm64 and Linux x86_64/aarch64. Early work in progress.

`idf --help` lists every command; `idf <command> --help` explains one.

For coding agents: `npx skills add EdwinZhanCN/idf-next` installs a skill that teaches them to use `idf`.
Maintainer notes are in [docs/](docs/design.md).

License: [MIT](LICENSE).
