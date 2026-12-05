# idf-next design

idf-next replaces `idf.py`: one Rust binary, `idf`, driven by `idf.toml`, plus a
reproducible environment manager. A project holds only `idf.toml`, `idf.lock` and sources.

What idf-next owns: the project model (idf.toml → a generated CMake project), `idf.lock`, the
managed SDK, toolchains and Python venv, and the configuration UX. What it does not own: anything
that talks to a chip or reads firmware. Flashing, monitoring, erasing, image formats, size,
coredump, efuse and debugging are upstream's (esptool, esp-idf-monitor, parttool, mkuf2, mkdfu,
esp-idf-size, …), run through the SDK's own `idf.py` wherever it has the command, in a venv
the user never sees.

These docs hold what the code alone does not tell you: the invariants, the reasons behind
non-obvious choices, and how things were verified. The code is the source of truth for
*what* happens; when the two disagree, fix the docs (see "Keeping the docs true").

- Architecture, data flows, directory layouts, upstream environment: [architecture.md](architecture.md)
- What was verified on which hardware, known limitations, open questions: [status.md](status.md)
- Bumping ESP-IDF or other upstream pieces: [upgrading.md](upgrading.md)
- Machine-readable output (`--json`, later `idf serve`): [json.md](json.md)
- The usage skill for coding agents that use `idf`: [../skills/idf-next/](../skills/idf-next/SKILL.md)

## Invariants

No change may break these. If a change seems to need it, stop and ask the user.

1. **Project directory** holds only `idf.toml`, `idf.lock`, `src/` and optional `components/`
   (plus `build/`, the `compile_commands.json` symlink and the `.gitignore` that `idf new` writes).
   Never `CMakeLists.txt`, `sdkconfig`, `idf_component.yml`, `dependencies.lock`, `managed_components/`.
2. **External dependencies** are the ESP-IDF source, CMake, Ninja, cross GCC and the SDK's
   Python venv (plus OpenOCD and GDB for debug), all installed by `idf sdk install` into the
   global cache. Never rely on a system CMake or Ninja.
3. **Tool and SDK are decoupled.** idf-next has its own semver; the supported IDF range lives in
   `src/idf_support.rs` and has no upper bound (invariant 9 is what makes that hold). Python
   dependencies belong to the SDK, not to the wheel.
4. **Python is invisible.** No activation, no `export.sh`. Each command sets up its own environment.
5. **Native vs delegated** (below). `idf native` always passes straight through to `idf.py`.
6. **No SDK patches.** IDF's CMake framework and build-time scripts run unchanged. Writing
   `version.txt` into the source tree is not a patch: IDF reads it when there is no `.git`.
7. **One lock.** `idf.lock` pins IDF commit + source digest, toolchain hashes, Python version
   and resolution digest, and components. It is independent of the tool's version. Upgrading is
   an explicit action (`sdk use`, `update`). There is deliberately no global `--idf-version`.
8. **Artifacts stay in `build/`;** SDK, toolchains and venvs stay in `~/.idf-next/`.
9. **Upstream calls come from the SDK in use, never from a copy.** Where `idf.py` has the
   command, `idf` runs the SDK's own `idf.py` on the generated project. Where `idf` runs a tool
   itself, it takes the command line from the SDK at run time: kconfgen's from the build's
   `config-report` target (`ninja -t commands`), the monitor's from `idf.py monitor`
   (`idf_py_capture.py`), the component manager's by letting CMake configure run it. No
   argument list of one IDF release is written into the code, so a new IDF series needs no
   change, and when the SDK changes shape idf fails loudly instead of diverging silently.

## Native or delegated

- **Native**: what `idf.py` and IDF have no equivalent for, or do slowly: SDK/toolchain
  install, the idf.toml → CMake project generation, build orchestration, `config`'s fast path,
  serial port selection by USB VID/PID.
- **Delegated to idf.py**: flash, run and `app-flash` (`idf.py flash`/`*-flash`), erase of the
  whole chip in a project (`erase-flash`), image (`merge-bin`, `uf2`, `dfu`), `config menu`
  (`menuconfig`), debug (`openocd gdb`), and `idf native`.
- **Delegated with the SDK's command line**: monitor (esp-idf-monitor, arguments from
  `idf.py monitor`), Kconfig evaluation (kconfgen, the `config-report` target's command),
  component manager (CMake configure).
- **Delegated as plain tools** (separately versioned, no IDF-internal arguments): size, coredump,
  efuse, secure (`python -m <tool>`); erase of a region or partition and erase outside a project
  (esptool, parttool), which idf.py has no command for.
- **Delegation is a thin wrapper**: fill in arguments `idf` already knows (chip, port, ELF,
  map, build dirs), pass output through, return the exit code. Never parse human-readable
  upstream output; when structured data is needed use the tool's JSON (kconfgen `json` /
  `json_menus`, `esp-idf-size --format json2`, `dependencies.lock` converted with the venv's
  ruamel.yaml).
- **Port only when a delegated tool gets in the way** (slow, ugly, flaky), and only with a
  differential test. Likely candidates: Kconfig evaluation, the component resolver.
  Nothing that talks to a chip is ported: idf-next once flashed and monitored through espflash
  and had to own reset timing per board and chip revision, which only hardware could test.

## Module map

Each `src/` file is one module; `//!` headers say more.

| Area | Files |
| --- | --- |
| Entry, CLI, output | `main.rs`, `lib.rs` (loads user config, dispatches), `cli.rs` (clap tree + grouped help templates; a test checks every command is listed), `ui.rs`, `banner.rs` + `logo.rs` (terminal logo) |
| Commands | `commands/{build,new,config,deps,device,tools,sdk,env,doctor}.rs`; `commands::build::prepare` is the shared setup for anything touching a build dir |
| Project files | `manifest.rs` (idf.toml), `lockfile.rs` (idf.lock), `project.rs` (discovery, toml_edit edits validated before write), `diagnostic.rs`, `chip.rs`, `idf_support.rs`, `user_config.rs` |
| SDK & env | `home.rs`, `platform.rs`, `sdk.rs`, `idf_source.rs`, `tools_json.rs`, `python.rs`, `net.rs`, `archive.rs`, `fsx.rs` |
| Build & config | `build.rs` (idf.toml → CMake project), `deps.rs` (component manager glue), `kconfig.rs` + embedded `kconfig_why.py` |
| Device | `commands/device.rs` (flash, run, monitor, erase, image: idf.py and upstream invocations) + embedded `idf_py_capture.py`, `serial.rs` (port selection), `firmware.rs` (sdkconfig, app ELF) |

## Decisions that look wrong but are not

Read before "simplifying" any of these.

- **`build` drives CMake and Ninja itself, not `idf.py build`.** That interface is stable across
  IDF releases, and idf needs Ninja's output for progress and `--json`. Configure passes the
  cache entries idf.py passes (`PYTHON_DEPS_CHECKED`, `ESP_PLATFORM`, `CCACHE_ENABLE=False`,
  with `IDF_CCACHE_ENABLE=0` pinned in the environment), so idf.py run afterwards on the same
  build directory finds nothing to reconfigure.
- **`monitor` is not `idf.py monitor`, but takes its command line from it.**
  `idf_py_capture.py` runs the SDK's idf.py with `RunTool` patched to write the monitor's
  command line instead of starting it; idf then replaces `-m` and execs the monitor (on Unix).
  Exec: Ctrl+C and a `timeout`'s SIGTERM go straight to the monitor, which exits cleanly on
  both, and no idf.py parent is left holding the port. `-m` is
  `idf -C <root> -t <target> --profile <p> -p <port>`, so Ctrl+T Ctrl+F / Ctrl+A rebuild from
  `idf.toml`; the hidden `idf app-flash` exists for the latter.
- **`erase --partition` uses the build's partition table,** as IDF's own `erase-otadata` target
  does, not the one on the board: reading it needs esptool `read-flash`, which fails at 460800
  on some bridges (P4 v1.0 + CH343) where writing works. The cost: if the board holds another
  project's table, the offsets are this project's.
- **`run` passes `-b` to flashing only;** the monitor uses the console baud rate (`idf.py -b`
  applies to both, which is rarely what anyone wants).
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
  directly (~0.3 s vs ~3 s) with the command of the build's `config-report` target, minus its
  `--config`/`--defaults`/`--output`, and `build.ninja` is deleted so the next build
  reconfigures fully. That command is saved in `config/kconfgen-command` for when
  `build.ninja` is gone.
- **`config menu` runs `idf.py menuconfig` on the build's own `sdkconfig`,** started over from
  `idf.toml` before and put back from it afterwards, so only what reaches `idf.toml` lasts.
- **Dependencies are solved by CMake configure,** not by calling `prepare_components`: IDF's
  `build.cmake` knows the manager's interface version and arguments for its release.
- **`kconfig_why.py` exists** because `kconfig_menus.json` lacks prompt `if` conditions,
  select/imply sources and conditional defaults. It is only run to explain.
- **eFuse gate**: on real chips, burn subcommands require typing `burn` at a terminal and
  `--do-not-confirm` is refused, both before connecting. The burn/read-only lists in
  `commands/tools.rs` are hand-written; `tests/efuse_commands.rs` checks them against
  `espefuse --help` for every chip (skipped when no SDK is installed).
- **`debug` adds no OpenOCD arguments of its own.** Boards differ (adapter, board file, chip
  quirks such as the `-c 'gdb_memory_map disable'` a P4 v1.3 once needed), and the SDK's default
  already picks `board/<chip>-builtin.cfg` for chips with USB-Serial-JTAG. The user writes the
  rest in `[debug] openocd`, which becomes `OPENOCD_COMMANDS` unless that is already set.
- **A failed flash for esp32p4 adds a hint about `ESP32P4_SELECTS_REV_LESS_V3`** whenever it is
  not set: IDF builds for P4 v3 by default and esptool refuses that image on earlier chips. The
  hint is added without parsing esptool's output.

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

## Keeping the docs true

`docs/` replaces the old PLAN.md and docs site. When a change alters behaviour, a layout, an
environment variable, a verification result or a limitation, update the matching doc **in the
same commit**. If it changes what a user types or sees (commands, options, idf.toml keys,
errors an agent would hit), update `skills/idf-next/` too. Record a verification only after
actually running it, with the hardware and SDK version used. Remove statements the code no
longer supports.
