# Upgrading upstream

Covers a new ESP-IDF patch release (6.0.x), a new ESP-IDF series (6.1 and later), changed
upstream tools (esptool, esp-idf-monitor, component manager, kconfgen, espefuse, esp-idf-size,
OpenOCD), Rust crate bumps, and the regression checks that prove nothing broke.

idf-next delegates heavily, so most maintenance is keeping up with upstream. This checklist
assumes the invariants in [design.md](design.md).

Work on a branch. Record every check you actually ran, with host, SDK version and board, in
[status.md](status.md). Don't record a check you skipped. If the change affects how `idf`
is used (supported range, chips, commands), update the usage skill in `skills/idf-next/` too.

## A. New ESP-IDF patch release (e.g. 6.0.4)

No code change is expected: the range `>=6.0.0, <6.1.0` already covers it.

1. In a scratch project: `idf sdk use 6.0.4`, then `idf doctor` (tools, version regexes, Python deps).
2. Run the regression checks below (at least R1–R4).
3. If something broke, find out whether upstream changed a format listed in C before patching anything.

## B. New ESP-IDF series (e.g. 6.1)

Every place the code knows the series:

- `src/idf_support.rs`: the `supported_idf_range!` macro and `DEFAULT_IDF`.
  Decide whether the old series stays supported. The range is one semver requirement.
- `src/chip.rs` `KNOWN_CHIPS` and the "not a chip ESP-IDF 6.0 supports" message in
  `src/commands/new.rs`: compare with the new series' stable targets.
- Tests and fixtures that hard-code `6.0` (`git grep -n '6\.0' src tests`). Update the
  ones that mean "the supported series", not the ones that just need any valid version.
- `src/tools_json.rs` refuses any `tools.json` format other than version 3.
- `src/python.rs`: constraints URL `dl.espressif.com/dl/esp-idf/espidf.constraints.v<series>.txt`
  and which requirements files count as non-optional.
- `src/idf_source.rs`: release zip layout (`esp-idf-v<tag>/` prefix; `vX.Y` tag for x.y.0).
- Things IDF may change underneath (re-check each against the new source):
  - `kconfig.cmake` arguments that `src/kconfig.rs` copies to run kconfgen directly, and the
    shape of `kconfig_menus.json` / `sdkconfig.json`
  - the menuconfig environment and the `esp_menuconfig` module
  - how `idf.py` runs the device tools, which `src/commands/device.rs` mirrors: the
    arguments `tools/idf_py_actions/serial_ext.py` gives esp-idf-monitor (pinned by the
    `monitor_args_match_idf_py` test), the build targets `flash`, `app-flash`,
    `bootloader-flash`, `partition-table-flash`, `uf2`, `dfu` and the `merge-bin` command,
    `run_serial_tool.cmake`'s ESPPORT/ESPBAUD, and `parttool.py`'s arguments
  - `idf_component_manager.prepare_components` arguments and the `dependencies.lock` format (`src/deps.rs`)
  - `project.cmake` as the CMake entry point. If Build System v2 has become the default, stop
    and discuss it with the user before changing anything.
  - OpenOCD board config names (`board/<chip>-builtin.cfg`) and whether the P4 < v3
    `gdb_memory_map` workaround still applies
- Then run every regression check.

## C. Upstream tool formats `idf` depends on

These are the only upstream outputs `idf` reads. If any of them changes, idf breaks without
any compile error:

| Upstream | What idf reads | Where |
| --- | --- | --- |
| kconfgen | `config/kconfig_menus.json`, `config/sdkconfig.json` | `kconfig.rs` |
| Kconfig library | internals used by `kconfig_why.py` | `kconfig_why.py` |
| component manager | `dependencies.lock` via ruamel.yaml, `prepare_components` CLI | `deps.rs` |
| esp-idf build | `project_description.json` (`target`, `app_elf`, `monitor_baud`, `monitor_toolprefix`, `min_rev`), `sdkconfig`, `flash_args` | `firmware.rs`, `commands/device.rs` |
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
- **R4 Same calls as idf.py**: for one build,
  - compare `idf image --format bin|uf2|dfu` (plus dfu with `ESP_DFU_PART_SIZE=0x10000`)
    byte for byte against `idf native merge-bin / uf2 / dfu`, and `idf size -- --format json2`
    against `idf native size --format json2`;
  - with a port that does not exist (`-p /dev/no-such-port`, so nothing is written), compare
    the `esptool …` line printed by `idf flash`, `idf flash --app` and
    `idf native -- -p … -b 460800 flash / app-flash`;
  - compare the arguments in `idf -v monitor -p …` with the `Executing "…idf_monitor.py …"`
    line of `idf native -- -p … monitor` (equal up to `-m`). Wrap both in a timeout.
    If they differ because upstream changed, update `monitor_args` and its test.
- **R5 On hardware** (say which board): `idf run`, trigger a panic and check the backtrace
  decodes, replug USB while monitoring, Ctrl+T Ctrl+A in the monitor, `idf erase --partition`, `idf config menu` round-trip,
  one registry dependency, `idf efuse summary`, and a `idf debug` session.
