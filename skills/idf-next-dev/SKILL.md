---
name: idf-next-dev
description: Design rules, architecture and hard-won decisions of idf-next (the `idf` Rust binary that drives ESP-IDF from idf.toml). Read before changing any code under src/ or tests/, before answering how idf-next works or why it does something, and before deciding whether to implement a feature natively or delegate it to an upstream ESP-IDF tool.
---

# Working on idf-next

idf-next is a personal ESP-IDF toolchain: one Rust binary, `idf`. A project holds only
`idf.toml`, `idf.lock` and sources. The daily loop is native Rust; everything else is
delegated to upstream Python tools running in a venv that `idf` manages and the user never sees.

This skill holds what the code alone does not tell you: the invariants, the reasons behind
non-obvious choices, and how things were verified. The code is the source of truth for
*what* happens; when the two disagree, fix this skill (see "Keeping this skill true").

- Architecture, data flows, directory layouts, upstream environment: [references/architecture.md](references/architecture.md)
- What was verified on which hardware, known limitations, open questions: [references/status.md](references/status.md)
- Bumping ESP-IDF, espflash or other upstream pieces: the `idf-next-upgrade` skill

## Invariants

No change may break these. If a change seems to need it, stop and ask the user.

1. **Project directory** holds only `idf.toml`, `idf.lock`, `src/` and optional `components/`
   (plus `build/`, the `compile_commands.json` symlink and the `.gitignore` that `idf new` writes).
   Never `CMakeLists.txt`, `sdkconfig`, `idf_component.yml`, `dependencies.lock`, `managed_components/`.
2. **External dependencies** are the ESP-IDF source, CMake, Ninja, cross GCC and the SDK's
   Python venv (plus OpenOCD and GDB for debug), all installed by `idf sdk install` into the
   global cache. Never rely on a system CMake or Ninja.
3. **Tool and SDK are decoupled.** idf-next has its own semver; the supported IDF range lives in
   `src/idf_support.rs`. Python dependencies belong to the SDK, not to the wheel.
4. **Python is invisible.** No activation, no `export.sh`. Each command sets up its own environment.
5. **Native vs delegated** (below). `idf native` always passes straight through to `idf.py`.
6. **No SDK patches.** IDF's CMake framework and build-time scripts run unchanged. Writing
   `version.txt` into the source tree is not a patch: IDF reads it when there is no `.git`.
7. **One lock.** `idf.lock` pins IDF commit + source digest, toolchain hashes, Python version
   and resolution digest, and components. It is independent of the tool's version. Upgrading is
   an explicit action (`sdk use`, `update`). There is deliberately no global `--idf-version`.
8. **Artifacts stay in `build/`;** SDK, toolchains and venvs stay in `~/.idf-next/`.
9. **Native means byte-identical.** Anything implemented natively must produce output
   byte-identical to the upstream tool it replaces, proven by a differential test.

## Native or delegated

- **Native**: frequent, latency-sensitive, or output must look good: SDK/toolchain install,
  build orchestration, flash, monitor, erase, image export (merge-bin, UF2, DFU).
- **Delegated**: infrequent, risky, or large and moving with IDF: Kconfig evaluation
  (kconfgen), menuconfig, ldgen, component manager, size, coredump, efuse, secure, debug.
- **Delegation is a thin wrapper**: fill in arguments `idf` already knows (chip, port, ELF,
  map, build dirs), pass output through, return the exit code. Never parse human-readable
  upstream output; when structured data is needed use the tool's JSON (kconfgen `json` /
  `json_menus`, `esp-idf-size --format json2`, `dependencies.lock` converted with the venv's
  ruamel.yaml).
- **Port only when a delegated tool gets in the way** (slow, ugly, flaky), and only with a
  differential test. Likely candidates: Kconfig evaluation, the component resolver.
  eFuse and secure are never ported.

## Module map

Each `src/` file is one module; `//!` headers say more.

| Area | Files |
| --- | --- |
| Entry, CLI, output | `main.rs`, `lib.rs` (loads user config, dispatches), `cli.rs` (clap tree + grouped help templates; a test checks every command is listed), `ui.rs`, `banner.rs` + `logo.rs` (terminal logo) |
| Commands | `commands/{build,new,config,deps,device,tools,sdk,env,doctor}.rs`; `commands::build::prepare` is the shared setup for anything touching a build dir |
| Project files | `manifest.rs` (idf.toml), `lockfile.rs` (idf.lock), `project.rs` (discovery, toml_edit edits validated before write), `diagnostic.rs`, `chip.rs`, `idf_support.rs`, `user_config.rs` |
| SDK & env | `home.rs`, `platform.rs`, `sdk.rs`, `idf_source.rs`, `tools_json.rs`, `python.rs`, `net.rs`, `archive.rs`, `fsx.rs` |
| Build & config | `build.rs` (idf.toml → CMake project), `deps.rs` (component manager glue), `kconfig.rs` + embedded `kconfig_why.py` |
| Device | `firmware.rs`, `serial.rs`, `monitor.rs`, `image.rs` |

## Decisions that look wrong but are not

Read before "simplifying" any of these.

- **Reset exactly once in `run`.** espflash already resets after writing; a second reset
  interrupts the boot (on P4 USB-Serial-JTAG: a second `CHIP_USB_UART_RESET` near `app_main`,
  repeated resets can panic the ROM). So `run` flashes with `NoResetNoStub` and the monitor
  resets after opening the port and setting the baud, which also keeps UART-bridge boards from
  losing the first lines. Open the port releasing **RTS before DTR**; reversed, opening resets.
- **`sdkconfig` is deleted when `sdkconfig.defaults` changes.** IDF defaults only fill missing
  values; `idf.toml` is the single source of truth.
- **Hex-looking strings are emitted verbatim in `sdkconfig.defaults`.** Kconfig reads hex
  symbols as hex, so `4096` would become 0x4096.
- **`src/Kconfig*` gets a `source "<abs path>"` stub,** not a copy: `rsource` inside it
  resolves relative to the file's location.
- **The generated `build/<t>/<p>/project/` is the component manager's project dir.** That is
  why `managed_components/` and `dependencies.lock` never reach the project, and why the
  resolver did not need porting.
- **Fresh build dirs get a `dependencies.lock` seeded from `idf.lock` without `manifest_hash`**,
  so the manager re-solves starting from locked versions (no drift). Git deps can't be seeded
  that way (the manager re-resolves branches), so the locked commit is written as the
  generated manifest's `version`; `rev` in `idf.toml` is untouched.
- **No dependencies → no manifest and `IDF_COMPONENT_MANAGER=0`,** to keep configure fast.
- **IDF source is fetched by HTTP Range** from the release zip, skipping `.git` entries
  (~130 MB of ~2 GB), CRC-checked per entry. Hence `IDF_SKIP_CHECK_SUBMODULES=1`, the
  `version.txt`, and the harmless "not a git repository" warning from `idf.py`. Tag for x.y.0
  is `vX.Y`, not `vX.Y.0`.
- **Python resolution** uses the bundled uv: `uv pip compile --universal --generate-hashes
  --exclude-newer <fixed time>` over the SDK's non-optional requirements and Espressif's
  constraints, PyPI only (no Espressif extra index). The venv is named by the resolution digest.
  `IDF_TOOLS_PATH`/`IDF_PYTHON_ENV_PATH` point at it so IDF's own
  `check-python-dependencies` passes unchanged.
- **`config` avoids CMake** when only defaults or the partition table changed: kconfgen is run
  directly with `kconfig.cmake`'s arguments (~0.3 s vs ~3 s), and `build.ninja` is deleted so
  the next build reconfigures fully.
- **`kconfig_why.py` exists** because `kconfig_menus.json` lacks prompt `if` conditions,
  select/imply sources and conditional defaults. It is only run to explain.
- **eFuse gate**: on real chips, burn subcommands require typing `burn` at a terminal and
  `--do-not-confirm` is refused, both before connecting. The burn/read-only lists in
  `commands/tools.rs` are hand-written; `tests/efuse_commands.rs` checks them against
  `espefuse --help` for every chip (skipped when no SDK is installed).
- **`debug` on P4 rev < v3** (`ESP32P4_SELECTS_REV_LESS_V3`) adds `-c 'gdb_memory_map disable'`:
  the OpenOCD flash stub hits a PMP fault at `0x43ff8000`. With built-in USB-Serial-JTAG,
  `OPENOCD_COMMANDS=-f board/<chip>-builtin.cfg` is set unless the user set it.
- **espflash is pinned `=4.7.0` with the `cli` feature** only to reuse `ResolvingPrinter`
  (no SemVer guarantee). Do not call `DeviceInfo::rom()`: it links espflash's 7.7 MB of ROM
  ELFs; ROM ELFs come from the SDK's `esp-rom-elfs` instead.

## Conventions

- Errors are miette diagnostics; file errors point at line and column. Use
  `return Err(miette!(…))` rather than `bail!` in expression position (newer rustc lints it).
- Edit `idf.toml` with toml_edit only, preserving comments and formatting.
- Generated files are rewritten only when content changes (keeps Ninja incremental).
- Global cache writes hold `~/.idf-next/.lock`; completion markers (`sdk.toml`, `env.toml`)
  are written last.
- `--offline` forbids network; `--locked` fails if `idf.lock` would change. Respect both in
  any new code path.
- Snapshot tests use insta (`src/snapshots/`). CI runs `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- Commit messages are short and imperative; phase work was titled `P<n>: …`.

## Keeping this skill true

This skill and its references replace the old PLAN.md and docs site. When a change alters
behaviour, a layout, an environment variable, a verification result or a limitation, update
the matching section here **in the same commit**. Record a verification only after actually
running it, with the hardware and SDK version used. Remove statements the code no longer supports.
