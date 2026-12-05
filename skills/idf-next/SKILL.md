---
name: idf-next
description: Build, configure, flash and monitor ESP-IDF firmware with idf-next, the single `idf` binary driven by idf.toml. Use when a project has an idf.toml, when the user asks to create, build, flash or debug an ESP32 project with idf-next or the `idf` command, or when converting an ESP-IDF project (CMakeLists.txt, sdkconfig, idf.py) to idf-next. Not for plain idf.py projects the user wants to keep as they are.
---

# Using idf-next

`idf` drives ESP-IDF from one file, `idf.toml`. It installs the SDK, toolchains and Python
for itself, generates everything CMake needs under `build/`, and runs flashing, the monitor,
menuconfig and the other upstream tools through the SDK's own `idf.py`.
Supports ESP-IDF 6.0 and later (no upper bound) on macOS arm64, Linux x86_64 and Linux aarch64.

- Every command and option: [references/commands.md](references/commands.md)
- Every idf.toml key and its validation: [references/idf-toml.md](references/idf-toml.md)
- Machine-readable output, every event and result: [references/json-output.md](references/json-output.md)
- `idf <command> --help` is authoritative for the installed version.

## Setup

```sh
idf -V                          # installed?
uv tool install idf-next        # installs idf and the uv it needs, from PyPI
idf doctor                      # checks uv, SDK, toolchains, Python deps; read-only
```

Never run `export.sh`, activate a venv or install ESP-IDF by hand. `idf` does all of it.

## The project

```text
idf.toml        the only source of truth: name, chip, IDF version, config, deps, partitions
idf.lock        exact SDK commit, toolchain hashes, Python resolution, component versions; commit it
src/            all .c .cc .cpp .cxx .S .s files, recursively, form the main component; headers in src/
src/Kconfig     optional Kconfig / Kconfig.projbuild for the main component
components/     optional extra components, each with its own CMakeLists.txt
build/          generated; ignored by git
```

Rules:

- **Do not create** `CMakeLists.txt`, `sdkconfig`, `sdkconfig.defaults`, `partitions.csv`,
  `idf_component.yml`, `dependencies.lock` or `main/` in the project root. Express them in
  `idf.toml`. `idf` generates them under `build/<target>/<profile>/project/`.
- **Do not edit anything under `build/`**. It is regenerated, and `sdkconfig` there is
  deleted whenever the config in `idf.toml` changes.
- **Do not edit `idf.lock`**. Use `idf sdk use`, `idf add`, `idf update`.
- Change the IDF version only with `idf sdk use <6.0 | 6.0.3>`, which also installs and relocks.
- `compile_commands.json` in the root is a symlink to the latest build, for clangd.
- Code that needs `EMBED_FILES`/`EMBED_TXTFILES` or custom CMake can't live in `src/`. Put it
  in a component under `components/<name>/` with its own `CMakeLists.txt`.

## Everyday commands

```sh
idf new blink -t esp32s3        # new directory; `idf init` sets up the current one
idf build                       # first build installs the SDK (see below)
idf build -r                    # release profile; --profile <name> for others
idf -t esp32c6 build            # one-off chip; `idf target set esp32c6` changes idf.toml
idf flash                       # build + write every image; --app / --bootloader / --partition-table
idf size                        # esp-idf-size on the build's map file
idf clean                       # this target+profile; --all removes build/
```

Global options go before or after the command: `-C <dir>`, `-t <chip>`, `-p <port>`,
`-r`, `--profile`, `--offline`, `--locked`, `--no-input`, `--json`, `-v`, `-q`.

## Machine-readable output

**Prefer `idf --json <command>` when you need to read a result.** It prints one JSON object
per line on stdout and nothing else. The last line is the result:

```sh
idf --json build | tail -n 1
# {"type":"result","data":{"build_dir":"…","elf":"…","app":"…"},"elapsed_ms":6117,"exit_code":0,"ok":true}
```

- `ok` / `exit_code` say how it went; `data` holds the answer (`config get` → `value`,
  `sdk list` → `sdks`, `doctor` → `checks`, …).
- On failure read `error.message` and `error.help`. idf.toml errors add `file`, `line`,
  `column`, `label`. With several boards, `error.data.ports` lists them for `-p`.
- Compiler errors are the `{"type":"log","tool":"ninja",…}` lines before the result.
- `--json` implies `--no-input`. `monitor`, `run`, `config menu` and `size` are refused with
  exit code 2 and a `help` naming the alternative.

Details: [references/json-output.md](references/json-output.md).

**The first build downloads a lot.** If the SDK in `idf.lock` (or the latest matching release
when there is no lock) isn't installed, `idf` fetches the source (~130 MB), toolchains and Python
packages into `~/.idf-next/`. This takes minutes and a few GB of disk. Allow a long timeout, and
tell the user before you start it. Later builds with no changes take about 0.1 s.

For reproducible or CI builds use `idf --offline --locked build`: it never touches the network
and fails if `idf.lock` would change.

## Configuration (Kconfig)

Settings live in `[config]` (all profiles) and `[profile.<name>.config]`. Keys are Kconfig
symbols **without** `CONFIG_`. Use the commands instead of guessing:

```sh
idf config explain FREERTOS_HZ          # type, range, current value and why, deps, help
idf config get LOG_DEFAULT_LEVEL        # value only, for scripts
idf config set FREERTOS_HZ=1000 LOG_DEFAULT_LEVEL=debug
idf -r config set COMPILER_OPTIMIZATION_PERF=y   # writes [profile.release.config]
idf config diff                         # everything that differs from defaults, as TOML
```

- `config set` validates type and range, writes `idf.toml` (comments kept), then says if a value
  won't take effect and why. Read that output.
- Hex values must be strings: `PARTITION_TABLE_OFFSET = "0x9000"`. An integer `4096` would be
  read as 0x4096.
- Choices are set by enabling one option: `LOG_DEFAULT_LEVEL_DEBUG = true`, never
  `LOG_DEFAULT_LEVEL = "debug"`. `config set LOG_DEFAULT_LEVEL=debug` writes it correctly.
- `release` has no built-in optimisation. It is a separate build dir plus whatever you put in
  `[profile.release.config]`.
- After a build that reconfigured, `idf build` warns about unknown keys and values that had no
  effect. Fix those warnings; don't ignore them.

## Dependencies (component registry)

```sh
idf add espressif/led_strip             # writes ^<resolved version>
idf add espressif/button@^4.1
idf add mylib --git https://host/mylib.git --rev v1.0
idf add mylib --path ../mylib           # name must equal the directory name
idf remove espressif/button
idf update [names]                      # re-resolve within idf.toml's requirements
idf tree
```

These need network. Conditional deps (`targets = [...]`, `idf = "6.0"`) are written by hand in
idf.toml; see the reference. `managed_components/` and `dependencies.lock` stay inside `build/`.

## Devices: rules for agents

You usually have no terminal, so some commands behave differently. Follow these rules:

- **Port**: auto-detected by USB VID/PID. If several boards are connected, a run without a
  terminal fails and lists them. Pick one with `-p <port>` or `IDF_PORT`. Pass `--no-input`
  so `idf` never waits for a prompt.
- **Without a terminal, drive the monitor through stdin.** It reads one command per line and
  exits at the end of its input:
  ```sh
  printf 'expect --timeout 20 Hello\n' | idf run --no-input          # exit 0 once matched, 110 on timeout
  printf 'expect --timeout 30 boot done\napp-flash\nexpect --timeout 120 boot done\n' | idf monitor
  ```
  The regex is the rest of the line; don't quote it (quotes become part of the pattern).
  Commands: `expect [--timeout <s>] <regex>`, `reset`, `app-flash`, `flash`, `send <text>`,
  `sleep <s>`, `exit`. With no input at all (`</dev/null`, or started in the background) it
  never exits: bound it with `timeout 15 idf monitor` and it stops cleanly on SIGTERM.
  `monitor` resets the chip on start, so you capture the boot log; `--no-reset`
  attaches to running firmware. Backtraces are decoded with source lines. The monitor is
  esp-idf-monitor, so its output and Ctrl+T keys are the same as with `idf.py monitor`.
- **`idf config menu` needs a terminal.** Use `config set` instead, or ask the user to run it.
- **`idf erase`** with no options wipes the whole flash, including NVS. Confirm with the user
  first. `--partition <name>` and `--region <offset> <size>` are narrower.
- **`idf efuse` burn commands are irreversible and refuse to run without a human typing `burn`.**
  Never try to work around this. Read-only commands (`summary`, `dump`) are fine; use
  `idf efuse --virt …` to rehearse. Give the user the exact command to run themselves.
- `idf debug` starts OpenOCD + GDB interactively. Leave it to the user unless you can drive GDB.
  Adapters other than the chip's built-in USB-Serial-JTAG need `[debug] openocd` in idf.toml.

## When something fails

- `idf doctor` first; `-v` shows CMake configure output and the commands run.
- Flashing fails with a chip revision error on an ESP32-P4 before v3: add
  `ESP32P4_SELECTS_REV_LESS_V3 = true` to `[config]`; on a v3 chip with that key set, remove
  it (the error's help says which).
- Device errors (`could not open port`, `Failed to connect`, `A fatal error occurred`) come from
  esptool or esp-idf-monitor; their usual fixes apply (another program holding the port, boot
  mode, cable).
- idf.toml errors point at the line and column; fix exactly what they name.
- `idf native <idf.py args>` runs upstream idf.py on the same build directory and environment,
  for anything `idf` doesn't cover. Prefer `idf` commands when one exists.
- `eval "$(idf env --shell)"` exports the SDK environment for calling toolchain binaries
  directly (e.g. `xtensa-esp-elf-gdb`). Normal use never needs it.

## Converting an ESP-IDF project

1. `idf init -t <chip>` in a new directory (or `idf new`).
2. Copy `main/*` into `src/` (drop `main/CMakeLists.txt`; sources are found automatically).
   Keep `main/Kconfig.projbuild` as `src/Kconfig.projbuild`.
3. Turn each `CONFIG_X=…` line of `sdkconfig.defaults` into `[config]` (`X = …`, booleans as
   `true`/`false`, hex as strings, strings quoted). Target-specific defaults files become
   `[config]` only if you build for that target.
4. Turn the partition CSV into `[[partition]]` tables, in order.
5. Turn `main/idf_component.yml` dependencies into `[dependencies]` (or `idf add` each).
6. Move components into `components/`. Anything with custom CMake in `main` goes into a component.
7. `idf build`, then fix every `[config]` warning it prints. Delete the old CMake files and
   `sdkconfig` from the project root.
