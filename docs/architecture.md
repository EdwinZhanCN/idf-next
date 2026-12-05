# idf-next architecture

## `idf build`

```text
idf.toml, idf.lock, src/, components/
  │ project::discover, manifest validation
  ▼
commands::sdk::ensure_project
  lock exists and matches [project] idf → install exactly what the lock says (reuse if present)
  otherwise                              → resolve latest matching release, install, write lock
  ▼
build::generate  (each file rewritten only on content change)
  build/<target>/<profile>/project/
    CMakeLists.txt          SDKCONFIG, SDKCONFIG_DEFAULTS, EXTRA_COMPONENT_DIRS=components/,
                            then include IDF's project.cmake unchanged (paths as CMake bracket args)
    main/CMakeLists.txt     every source under src/ by absolute path (.c .cc .cpp .cxx .S .s,
                            recursive, hidden dirs skipped), INCLUDE_DIRS src/
    main/Kconfig*           `source "<abs>"` stubs for src/Kconfig, src/Kconfig.projbuild
    sdkconfig.defaults      [config] + [profile.<p>.config] (+ PARTITION_TABLE_CUSTOM)
    partitions.csv          from [[partition]]
    main/idf_component.yml  from [dependencies], written as JSON (valid YAML); only if any
    dependencies.lock       seeded from idf.lock in a fresh build dir
  ▼
  defaults changed → rm sdkconfig;  any generated file changed or no build.ninja → reconfigure
  cmake -G Ninja -S project -B build/<t>/<p> -DPYTHON=<venv python> -DIDF_TARGET=<chip> -DCCACHE_ENABLE=0
    (configure output hidden unless it fails or -v)
  ▼
deps::read_solved → deps::merge → idf.lock [[component]]   (deps.stamp skips unchanged merges)
commands::config::check_build → warnings for unknown / ineffective [config] keys
  ▼
cmake --build (Ninja output passed through)
  ▼
build/<t>/<p>/<name>.elf .bin .map, bootloader/, partition_table/, flasher_args.json
project root: compile_commands.json → latest build (left alone if a real file is there)
```

No-op rebuild ≈ 0.1 s; full example build ≈ 25 s (M-series Mac).

## Dependencies

`[dependencies]` value: requirement string, or a table with one of `version` / `git` (+ `rev`,
`subdir`) / `path`; conditions `targets = [...]` and `idf = "6.0"` become manifest `rules`
(`target in [...]`, `idf_version >=6.0.0,<6.1.0`). Path deps are written absolute and must be
named after their directory (the manager finds components by directory name).

`add` without a requirement solves with `*` and writes `^<resolved>`. `remove` prunes locks no
longer needed. `update [names]` drops those locks (and deps only they pulled in) and re-solves.
`add`/`update`/`tree` call the manager's `prepare_components` directly, without CMake.
Component downloads are cached in `~/.idf-next/components/` (`IDF_COMPONENT_CACHE_PATH`).
On solve failure the manager's NOTEs, progress dots and no-.git warnings are filtered; `-v` shows all.

## Device commands

Everything that talks to a chip is an upstream tool, run in the SDK environment the way
`idf.py` runs it (invariant 9). `idf` only picks the port and baud rate.

```text
idf run = idf flash, then idf monitor (as `idf.py flash monitor`)

idf flash [--app | --bootloader | --partition-table]
  commands::build::build
  serial::select_port   -p / IDF_PORT / config.toml port / USB VID-PID probe
                        (Espressif 303a:*, CP210x, CH340/CH343/CH9102, FTDI; macOS keeps /dev/cu.* only;
                         one → use it, several → prompt, --no-input or no tty → error listing them)
  cmake --build <dir> --target flash | app-flash | bootloader-flash | partition-table-flash
        ESPPORT=<port> ESPBAUD=<-b / flash_baud / 460800>
        → run_serial_tool.cmake → python -m esptool --chip <t> -p … -b … <the build's args>

idf monitor [--no-reset]       (no build; the SDK is the project's, or the newest installed outside one)
  exec python -m esp_idf_monitor, cwd = build/<t>/<p>/project, the arguments of idf.py monitor:
    -p <port> -b <-b / IDF_MONITOR_BAUD / MONITORBAUD / monitor_baud>
    --toolchain-prefix <monitor_toolprefix> [--decode-coredumps <ESP_COREDUMP_DECODE>]
    --target <t> [--revision <min_rev>] [--decode-panic backtrace if RISC-V]
    <app ELF> <other *.elf under the build dir> [--no-reset]
    -m "'<idf>' '-C' '<root>' '-t' '<t>' '--profile' '<p>' '-p' '<port>'"
  outside a project: -p <port> -b <-b or 115200> [--no-reset] only
```

- `project_description.json` and `sdkconfig` of the build dir supply the monitor's arguments;
  an unbuilt profile is an error asking for `idf build`.
- esp-idf-monitor appends `flash` or `app-flash` to its `-m` command for Ctrl+T Ctrl+F / Ctrl+A;
  `idf app-flash` is a hidden alias of `idf flash --app` for that.
- Without a tty, esp-idf-monitor runs non-interactively and exits on SIGINT or SIGTERM.
- `erase`: `python -m esptool [--chip <t>] -p … -b … erase-flash` (the `erase-flash` target's
  command), or `erase-region <off> <size>` after checking 4K alignment before connecting.
  `--partition` runs `parttool.py -p … -b … [--esptool-args before=… after=…]
  --partition-table-file <build>/partition_table/partition-table.bin
  --partition-table-offset <PARTITION_TABLE_OFFSET or 0x8000> erase_partition --partition-name <n>`,
  as the `erase-otadata` target runs otatool.py (it passes the source CSV; the binary is what
  was flashed). Unbuilt → error before connecting. Outside a project there is no table file,
  so parttool reads the table from the board, and no `--chip`; esptool detects it.
- `image`: `bin` is `python -m esptool --chip <t> merge-bin -o <out> @flash_args` in the build
  dir (the `merge-bin` target's command; default output `merged-binary.bin`); `uf2` and `dfu`
  run the build's targets (mkuf2 via esptool, mkdfu, which reads `ESP_DFU_PART_SIZE`) and copy
  `uf2.bin` / `dfu.bin` to `-o` if given.

## Config commands

Menu structure from `config/kconfig_menus.json`, values from `config/sdkconfig.json`. Other
values come from running kconfgen with `kconfig.cmake`'s arguments, defaults only, no sdkconfig
(= what a build produces from `idf.toml`). Kconfig's own defaults are cached in
`config/idf-defaults.json`, invalidated when `kconfig_menus.json` changes.

- `get`: choice → selected option name, hex → `0x…`, strings unquoted; inactive bool = false,
  other inactive symbols error with the unmet dependency.
- `set K=V…`: type/range checked; writes `[config]`, or `[profile.<p>.config]` when `-r`/`--profile`
  is explicit. Choices are written as the option (`LOG_DEFAULT_LEVEL=debug` →
  `LOG_DEFAULT_LEVEL_DEBUG = true`, siblings removed). Promptless symbols refused. Re-evaluates
  and explains values that did not take effect.
- `diff`: settable symbols differing from Kconfig defaults, split into "in idf.toml" and
  "changed as a consequence", printed as pasteable TOML; lists idf.toml entries equal to the default.
- `explain`: type, range, menu path, value and its source, default, dependencies with current
  values, prompt condition, select/imply sources, conditional defaults, defining file, help.
- `menu`: kconfgen writes an sdkconfig into `build/<t>/<p>/menuconfig/`, runs `esp_menuconfig`
  with IDF's menuconfig environment (deprecation NOTEs suppressed via a `runpy` wrapper), then
  writes changed settable symbols back to `idf.toml`, deleting entries returned to default
  when that verifiably changes nothing.

## Thin wrappers (`commands/tools.rs`)

All are `python -m <tool>` (debug: `idf.py openocd gdb`) with arguments filled in; anything
after `--` goes to upstream verbatim; exit code passed back.

| Command | Fills in |
| --- | --- |
| `size` | `<build>/<name>.map` when no map given |
| `secure` | nothing chip-related (espsecure) |
| `coredump` | `--chip`; selected port when no `--core`/`--port`; app ELF last |
| `efuse` | `--chip`, `--port` (not with `--virt`); burn gate described in design.md |
| `debug` | build dirs; `OPENOCD_COMMANDS` from `[debug] openocd` unless already set (otherwise idf.py's default for the target) |

## Global cache (`IDF_NEXT_HOME`, default `~/.idf-next`)

```text
sdk/<version>/                 one SDK, installed and removed as a unit
  esp-idf/                     source without .git, plus version.txt
  tools/<name>/<version>/      tools.json `install: always` tools + cmake + ninja
  python/<digest16>/           one venv per Python resolution
    venv/  espidf.constraints.vX.Y.txt  requirements.txt  env.toml (written last)
  sdk.toml                     written last; absent = incomplete install
downloads/                     content-addressed store (sha256-<hex>/, esp-idf/ sparse zips,
                               constraints/, python/) — enables offline reinstall
python/                        uv-managed interpreters (default 3.12)
components/                    component manager cache
uv-cache/                      uv wheel cache, hard-linked into venvs
.lock                          held while installing/removing
```

`sdk remove` deletes only `sdk/<version>/`, so `idf --offline --locked sdk install` rebuilds
it from `downloads/`. Toolchain archives are verified by sha256 and size, extracted to a temp
dir then renamed, 4 in parallel. The lock records archives for all three supported hosts so one
lock works on every machine. `IDF_GITHUB_ASSETS` mirrors downloads (idf_tools.py semantics);
`GITHUB_TOKEN` authenticates the releases API.

## `idf.lock`

`version = 1`; `[idf] version, commit, source`; `[python] version, exclude-newer,
constraints digest, requirements digest`; `[[tool]]` with per-host archive url/sha256/size;
`[[component]]` with source `registry+URL` / `git+URL#COMMIT` / `path+PATH`, version, hash.
Serialization is deterministic and atomic. `[project] idf` in idf.toml accepts only a series
(`"6.0"`) or an exact release (`"6.0.1"`), never a semver range.

## Environment given to upstream tools

| Variable | Value |
| --- | --- |
| `IDF_PATH` | `sdk/<v>/esp-idf` |
| `IDF_TOOLS_PATH` | `sdk/<v>/python/<digest16>` (holds the constraints file) |
| `IDF_PYTHON_ENV_PATH` | its `venv` |
| `ESP_IDF_VERSION` | series, e.g. `6.0` |
| tools.json `export_vars` | e.g. `OPENOCD_SCRIPTS`, `ESP_ROM_ELF_DIR` |
| `PATH` | venv bin, each tool's `export_paths`, `esp-idf/tools`, then the existing PATH |
| `IDF_TARGET` | chip (build-dir commands) |
| `IDF_SKIP_CHECK_SUBMODULES` | `1` |
| `IDF_COMPONENT_MANAGER` | `1` with dependencies, else `0` |
| `IDF_COMPONENT_CACHE_PATH` | `~/.idf-next/components` |

uv runs with `UV_CACHE_DIR`, `UV_PYTHON_INSTALL_DIR`, `UV_NO_CONFIG=1`, and without
`VIRTUAL_ENV`, `UV_PYTHON`, `UV_INDEX_URL`, `UV_EXTRA_INDEX_URL`. The uv binary is
`IDF_NEXT_UV`, else the `uv` beside the real path of `idf` (how the wheel installs it), else PATH.

`idf env` prints this environment; `--shell` prints POSIX exports.

## Variables and user config `idf` reads

Precedence: command line > environment > `~/.config/idf/config.toml` > built-in default.
Config file location: `$IDF_CONFIG`, else `$XDG_CONFIG_HOME/idf/config.toml`, else
`~/.config/idf/config.toml`; empty strings count as unset. Only keys `port` and `flash_baud`;
unknown keys are errors, and the file is read by every command except `--help`/`--version`.

Also read: `IDF_PORT`, `NO_COLOR`, `OPENOCD_COMMANDS`, `ESP_DFU_PART_SIZE`, `IDF_NEXT_HOME`,
`IDF_NEXT_UV`, `GITHUB_TOKEN`, `IDF_GITHUB_ASSETS`, and for the logo only `TERM`, `COLORTERM`,
`LC_ALL`/`LC_CTYPE`/`LANG`.

## Terminal logo

`assets/espressif_symbol_512.pbm` is embedded and rasterized to Braille at runtime using the
real cell aspect ratio (`TIOCGWINSZ` pixels, else `CSI 16 t` with an 80 ms timeout when stdin
and stdout are ttys, else 2.0; clamped to 1.6–2.6), diagonal gradient #FF8246 → #E8362D →
#B8123C. Drawn only for `idf`, `idf --help`/`help`, `idf --version`, when stdout is a tty, not
`TERM=dumb`, not `-q`; piped output is unchanged. Sizes 31/27/20 columns; help logo at most half
the screen height. Truecolor with `COLORTERM=truecolor|24bit`, red only for `linux`/`ansi`/`vt*`,
else 256 colours; ASCII when the locale is not UTF-8. Snapshots match the press kit's Python
reference byte for byte. The symbol is an Espressif trademark used under the press kit's guidelines.
