# Upgrading upstream

Covers a new ESP-IDF release, changed
upstream tools (esptool, esp-idf-monitor, component manager, kconfgen, espefuse, esp-idf-size,
OpenOCD), Rust crate bumps, and the regression checks that prove nothing broke.

idf-next delegates heavily, so most maintenance is keeping up with upstream. This checklist
assumes the invariants in [design.md](design.md).

Work on a branch. Record every check you actually ran, with host, SDK version and board, in
[status.md](status.md). Don't record a check you skipped. If the change affects how `idf`
is used (supported range, chips, commands), update the usage skill in `skills/idf-next/` too.

## A. New ESP-IDF release (patch or series)

No code change is expected. The supported range (`>=6.0.0`) has no upper bound, and idf takes
every IDF-specific command line from the SDK at run time (design.md, invariant 9), so a new
release works as soon as it is published.

1. In a scratch project: `idf sdk use <version>`, `idf doctor`, `idf build`, `idf config get`
   on any option, and `idf -v monitor -p /dev/no-such-port` (the monitor's command line is
   built by that SDK's idf.py).
2. If something fails, it fails at one of the points in C, with an error naming it. Fix that
   point; don't copy the new release's arguments into the code.

Worth a look for a new series, none of it blocking:

- `src/idf_support.rs` `DEFAULT_IDF`: the series `idf new` writes.
- `src/chip.rs` `KNOWN_CHIPS`: the series' stable targets (`SUPPORTED_TARGETS` in
  `tools/idf_py_actions/constants.py`). Only used for `idf target list` and hints.
- `src/tools_json.rs` refuses any `tools.json` format other than version 3.
- `src/python.rs`: constraints URL `dl.espressif.com/dl/esp-idf/espidf.constraints.v<series>.txt`
  and which requirements files count as non-optional.
- `src/idf_source.rs`: release zip layout (`esp-idf-v<tag>/` prefix; `vX.Y` tag for x.y.0).
- `project.cmake` as the CMake entry point. If Build System v2 has become the default, stop
  and discuss it with the user before changing anything.

## B. Raising the lower bound

To drop an old series, raise `supported_idf_range!` in `src/idf_support.rs` and the tests that
name it.

## C. Upstream tool formats `idf` depends on

These are the only upstream shapes `idf` relies on. Each fails with an error naming it when it
changes:

| Upstream | What idf relies on | Where |
| --- | --- | --- |
| esp-idf build | a `config-report` target whose command runs `python -m kconfgen` with `--kconfig`, `--sdkconfig-rename`, `--env-file` | `kconfig.rs` (`Kconfgen::from_ninja`) |
| idf.py | the actions `flash`, `app-flash`, `bootloader-flash`, `partition-table-flash`, `erase-flash`, `merge-bin -o`, `uf2`, `dfu`, `menuconfig`, `monitor`, `openocd gdb`; `idf_py_actions.tools.RunTool` with `tool_name`/`args`/`cwd`/`env`, the monitor started as tool `idf_monitor` with a `-m` argument | `commands/device.rs`, `idf_py_capture.py` |
| kconfgen | `config/kconfig_menus.json`, `config/sdkconfig.json` | `kconfig.rs` |
| Kconfig library | internals used by `kconfig_why.py` (only for explanations) | `kconfig_why.py` |
| component manager | `dependencies.lock` via ruamel.yaml | `deps.rs` |
| esp-idf build | `project_description.json` (`app_bin`, `app_elf`, `project_name`), `flasher_args.json`, `sdkconfig` | `commands/build.rs`, `firmware.rs` |
| espefuse | "Burn commands" and "Read commands" in `--help` | `tests/efuse_commands.rs` vs `commands/tools.rs` |
| esp-idf-size | arguments only (output passed through) | `commands/tools.rs` |

## D. Rust crates

Other crates: bump them freely, as long as `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings` and `cargo test` pass.

## Regression checks

R1–R4 need no hardware and are also how the original phase gates were verified. CI does not
run them yet (it has no SDK), so run them by hand.

- **R1 Unit and CLI tests**: `cargo test`. With an SDK installed this also runs
  `tests/efuse_commands.rs`. Make sure the output does not say "skipped: no SDK installed".
- **R2 Reproducible SDK**: `idf sdk remove <v>`, then `idf --offline --locked sdk install`.
  The rebuilt tree must be byte-identical (hash the directory before and after), and
  `idf.lock` must be unchanged.
- **R3 Example builds**: convert a sample of the series' own examples to the idf.toml layout
  (`main/` → `src/`, `sdkconfig.defaults[.<target>]` → `[config]`, partition CSV →
  `[[partition]]`). Cover esp32, esp32s3, esp32c6, esp32h2, esp32p4, and include at least one
  example that uses `Kconfig.projbuild` with `rsource`. Build each with
  `idf --offline --locked build`. Afterwards the project directory must hold only
  `idf.toml`, `idf.lock`, `src/`, `components/`, `build/` and `compile_commands.json`.
- **R4 Device commands without a board**: with a port that does not exist
  (`-p /dev/no-such-port`, so nothing is written), `idf flash`, `idf erase` and
  `idf -v monitor` (in a timeout) must reach esptool / esp-idf-monitor; `idf image --format
  bin|uf2` must write its file. `idf native -- size` right after `idf build` must not run CMake.
- **R5 On hardware** (optional; say which board): `idf run`, trigger a panic and check the backtrace
  decodes, replug USB while monitoring, Ctrl+T Ctrl+A in the monitor, `idf erase --partition`, `idf config menu` round-trip,
  one registry dependency, `idf efuse summary`, and a `idf debug` session.
