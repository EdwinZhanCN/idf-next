---
name: idf-next-upgrade
description: Checklist for moving idf-next onto new upstream versions - a new ESP-IDF patch release (6.0.x), a new ESP-IDF series (6.1 and later), a new espflash, or changed upstream tools (component manager, kconfgen, espefuse, esp-idf-size, OpenOCD) - and for re-running the regression checks that prove nothing broke. Use when the user asks to support, test against or bump any of these, or when an upstream release breaks idf.
---

# Upgrading upstream

idf-next delegates heavily, so most maintenance is keeping up with upstream. Read the
`idf-next-dev` skill first; this checklist assumes its invariants.

Work on a branch. Record every check you actually ran, with host, SDK version and board, in
`idf-next-dev/references/status.md`. Don't record a check you skipped.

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
  - `flasher_args.json` and the image header that `src/firmware.rs` reads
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
| esp-idf build | `flasher_args.json`, `sdkconfig`, image headers | `firmware.rs` |
| espefuse | "Burn commands" and "Read commands" in `--help` | `tests/efuse_commands.rs` vs `commands/tools.rs` |
| esp-idf-size | arguments only (output passed through) | `commands/tools.rs` |

## D. espflash

Pinned `=4.7.0` with the `cli` feature only for `ResolvingPrinter`, which has no SemVer
guarantee. Before bumping:

- Read the changelog for changes to `ResolvingPrinter`, `ResetAfterOperation`, `NoResetNoStub`,
  connection and reset strategies, and the minimum rustc version (`rust-version` in Cargo.toml).
- Check that `DeviceInfo::rom()` is still not called. Calling it links 7.7 MB of ROM ELFs.
  Compare release binary sizes before and after.
- Run R5 on hardware. Reset timing regressions only show up on a real board.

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
- **R4 Byte-identical natives**: for one build, compare `idf image --format bin|uf2|dfu`
  (plus dfu with `ESP_DFU_PART_SIZE=0x10000`) against `idf native merge-bin / uf2 / dfu`.
  Compare `idf size -- --format json2` against `idf native size --format json2`.
- **R5 On hardware** (say which board): `idf run`, trigger a panic and check the backtrace
  decodes, replug USB while monitoring, `idf erase --partition`, `idf config menu` round-trip,
  one registry dependency, `idf efuse summary`, and a `idf debug` session.
