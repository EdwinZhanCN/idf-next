# `--json`: machine-readable output

Reference for `idf --json`, schema 1. The usage skill (`skills/idf-next/`) teaches agents to
use it; tests/json.rs checks the protocol.

## Why

Agents and, later, a GUI need to read what `idf` did without parsing text written for people.
Without `--json`, `idf` prints human status lines and progress bars on stderr, query results as
free-form text on stdout, and lets upstream tools write straight to the terminal.

`--json` is the foundation for everything after it. `idf serve` (JSON-RPC over stdio, for a
GUI) carries the same events and results, so getting them right once serves both.

## Decisions

1. **One global flag, `--json`.** It switches the encoding, not the behaviour: a command
   does the same work and reports the same information as without it.
2. **NDJSON on stdout, for every command.** One JSON object per line. The first line is a
   `start` event and the last line is a `result` event. Query commands put their data in
   `result`. Consumers have one rule: read lines, and the last one says how it went.
   (A command-line usage error is the one exception: it is caught before the command starts,
   so the output is the `result` line alone.)
3. **Nothing else on stdout.** Upstream output never reaches stdout raw: it is captured and
   wrapped in `log` events. `idf` writes nothing to stderr in this mode except panics.
4. **No parsing of upstream human output** (design.md, "Native or delegated"). Upstream lines
   are passed through as opaque `log` text. Structure comes only from formats meant for
   machines: idf's own state, kconfgen JSON, `project_description.json`, ninja's
   `NINJA_STATUS`, GCC's SARIF output.
5. **Exit codes do not change.** `result.ok` and the process exit code always agree.
6. **`--json` implies `--no-input`.** A prompt becomes an error result.
7. **Interactive commands are refused, not degraded.** They return an error result with a
   `help` naming the alternative (see "Not supported").
8. **Additive evolution.** New fields and event types may appear in any release; consumers
   ignore what they do not know. Removing or changing a field bumps `schema` in `start`.
9. **Captured logs follow the human mode.** Output that `idf` hides unless `-v` is given or
   the step fails (CMake configure, kconfgen, the component manager, uv) is hidden the same
   way in JSON mode. A GUI that wants it always passes `-v`.
10. **Artifacts are the images people use**: bootloader, partition table, app, ELF and map
    from `build`, and the file `image` writes. Other images in `flasher_args.json`
    (otadata, data partitions) are not reported; they are in the build directory.

## Wire format

- UTF-8, one compact JSON object per line, `\n`-terminated.
- Every object has `type`. Field names are `snake_case`.
- Paths are absolute strings. Byte counts are integers. Kconfig values keep their idf.toml
  types: booleans, integers, and strings (hex stays a string such as `"0x8000"`, as idf.toml
  writes it).

### Events

| `type` | When | Fields |
| --- | --- | --- |
| `start` | First line | `schema` (1), `idf_next` (tool version), `command` (e.g. `"config get"`), `project` (root, or null), `target`, `profile` (null outside a project) |
| `status` | A step that `idf` would print as a status line | `verb` (`"Building"`, `"Flashing"`, …), `message`, `detail` (true for lines shown only with `-v`) |
| `warning` | A warning | `message`, `help` (optional) |
| `progress` | A measurable step (downloads, extraction, compile) | `id` (stable within the run), `label`, `done`, `total` (null if unknown), `unit` (`"bytes"` or `"items"`), `finished` (bool). Throttled to about 4 per second per `id`; the `finished` event is always sent. |
| `log` | A line from an upstream tool | `tool` (`"cmake"`, `"ninja"`, `"esptool"`, `"parttool"`, `"mkuf2"`, `"mkdfu"`, `"kconfgen"`, `"kconfig"`, `"component-manager"`, `"uv"`), `stream` (`"stdout"` or `"stderr"`), `line` (without the line ending; `\r` also ends a line) |
| `artifact` | A file the command produced | `kind` (`"bootloader"`, `"partition-table"`, `"app"`, `"elf"`, `"map"`, `"image"`), `path`, `bytes` |
| `diagnostic` | A compiler diagnostic (phase 2) | `level`, `message`, `file`, `line`, `column`, `end_column`, `tool` (`"gcc"`) |
| `result` | Last line | `ok`, `exit_code`, `elapsed_ms`, then `data` (when `ok`) or `error` (when not) |

Example, `idf --json build` on a project that is already configured:

```json
{"type":"start","schema":1,"idf_next":"0.2.0","command":"build","project":"/w/blink","target":"esp32s3","profile":"dev"}
{"type":"status","verb":"Building","message":"blink for esp32s3 (dev)","detail":false}
{"type":"progress","id":"compile","label":"Compiling","done":12,"total":84,"unit":"items","finished":false}
{"type":"log","tool":"ninja","stream":"stdout","line":"/w/blink/src/main.c:7:5: warning: unused variable 'x' [-Wunused-variable]"}
{"type":"progress","id":"compile","label":"Compiling","done":84,"total":84,"unit":"items","finished":true}
{"type":"artifact","kind":"app","path":"/w/blink/build/esp32s3/dev/blink.bin","bytes":183904}
{"type":"artifact","kind":"elf","path":"/w/blink/build/esp32s3/dev/blink.elf","bytes":4579464}
{"type":"result","ok":true,"exit_code":0,"elapsed_ms":8123,"data":{"build_dir":"/w/blink/build/esp32s3/dev","elf":"/w/blink/build/esp32s3/dev/blink.elf","app":"/w/blink/build/esp32s3/dev/blink.bin"}}
```

Keys other than `type` are written in alphabetical order; `type` always comes first.

### Errors

`error` is idf's miette diagnostic, flattened:

```json
{"type":"result","ok":false,"exit_code":1,"elapsed_ms":12,"error":{
  "message":"loading the project",
  "help":null,
  "file":"/w/blink/idf.toml","line":5,"column":2,
  "label":"unknown field `bulid`, expected one of `project`, `config`, …",
  "causes":["invalid idf.toml"],
  "data":null}}
```

- `message` is the outermost message; `causes` lists the rest of the chain, outermost first.
- `help` is the first help text found walking the chain.
- `file`, `line`, `column` (1-based) and `label` come from the first diagnostic in the chain
  that has source code, and its first label. They are null when the error is not about a file.
- `data` is null, except:
  - errors an agent can act on directly. In schema 1 that is "several serial ports":
    `{"ports":[{"name":"/dev/cu.usbmodem2101","usb":"303a:1001","kind":"USB-Serial-JTAG"}]}`.
  - commands that report what they found before failing: `doctor` with problems puts its
    usual `data` (the checks) here.
- A failed step whose output was captured emits that output as `log` events (stdout and
  stderr together, `stream` `"stderr"`) before the result; the human mode prints it as part
  of the error instead.
- Command-line usage errors (clap) produce a single `result` line with no `start`,
  `exit_code` 2, `error.message` set to clap's first line and `help` to its tips (or "Run
  `idf --help` for usage."). `--json` is found by scanning argv up to `--`. `--help` and
  `--version` stay human.

## Upstream output

- Upstream processes get pipes for stdout and stderr (`ui::run`). A reader thread per pipe splits lines on
  `\n` and `\r` and emits `log` events in arrival order.
- Visibility follows the human mode, so `--json` is as quiet as a normal run:
  - CMake configure, kconfgen, the component manager and uv: their lines are emitted only with
    `-v` or when the step fails, as in the human mode (`ui::failed_output`).
  - Compile: `idf` sets `NINJA_STATUS` to a marker it chooses (a format ninja documents for
    exactly this), turns marked lines into `progress` events with `id` `"compile"`, and emits
    every other line (warnings, errors, linker output) as `log`. With `-v` the marked lines
    are also kept as `log`.
  - esptool, parttool, mkuf2 and mkdfu: every line, live.
- Colour stays off: the tools see pipes, not a terminal.

## Results per command

`data` for each command. Field lists are what v1 promises; more may be added.

| Command | `data` |
| --- | --- |
| `new`, `init` | `path`, `name`, `target`, `idf` |
| `add` | `added`: `[{name, requirement, version}]` (`requirement` as written to idf.toml, `version` resolved) |
| `remove` | `removed`: names |
| `update` | `updated`: `[{name, from, to}]`, `added`: `[{name, version}]` (components that are new in idf.lock) |
| `tree` | `idf` (version), `direct` (names), `components`: `[{name, version, source, requires: [names]}]`, flat, no repetition; `source` as in idf.lock |
| `target list` | `current` (or null), `chips` |
| `target set` | `previous`, `target` |
| `config get` | `key`, `kind` (`bool`/`int`/`hex`/`string`/`choice`), `value` (for a choice: the selected option's name) |
| `config set` | `set`: `[{key, value, previous, table}]` (`table` is `"config"` or `"profile.<p>.config"`; a choice is set through its option, so `key` is the option) |
| `config diff` | `own`, `derived`: `[{key, value, default, note}]`; `already_default`: keys |
| `config explain` | `name`, `kind`, `value` (null when inactive), `help`, `rows`: `[{label, text}]` (the lines people see: `menu`, `value`, `default`, `depends on`, `selected by`, `defined at`, …; a continuation line repeats its label). A choice adds `options`: `[{name, title, selected, default}]`. |
| `build` | `build_dir`, `elf`, `app` (artifacts are also events) |
| `flash` | `port`, `baud`, `targets` (the build targets run, e.g. `["app-flash"]`) |
| `erase` | `port`, `what` (`"all"`, `{partition}` or `{offset, size}` as hex strings) |
| `image` | `format` (`bin`/`uf2`/`dfu`), `path`, `bytes`; also an `image` artifact |
| `clean` | `removed`: paths |
| `sdk list` | `sdks`: `[{version, path, complete, supported, python: [versions], used_by_project}]` |
| `sdk install`, `sdk use` | `version`, `path`, `python` |
| `sdk remove` | `version`, `path` |
| `sdk path` | `version`, `path` |
| `env` | `vars` (object), `path` (directories prepended to PATH) |
| `doctor` | `checks`: `[{section, status ("ok"/"warning"/"fail"), message, hint}]`, `failures`, `warnings`; with failures the result is an error carrying this as `error.data` |

`config explain`'s `rows` are text for people; the structured parts an agent needs (`value`,
`kind`, the options of a choice) have their own fields.

### Not supported

Each returns an error result, exit code 2, with this `help`:

| Command | Instead |
| --- | --- |
| `monitor`, `run` | `idf --json flash`, then drive `idf monitor` through stdin (`expect`, `exit`) |
| `config menu` | `config set`, `config explain` |
| `debug`, `native` | none: interactive or pure passthrough |
| `size`, `coredump`, `efuse`, `secure` | the tool's own JSON, e.g. `idf size -- --format json2`, `idf efuse summary --format json` |
| `completions` | none |

## Implementation

- `src/json.rs` owns the wire format: `event`, `start`, `set_data` / `output` (a command's
  `data`, or its human rendering), `artifact`, `finish` (the `result` line and exit code),
  `usage_error`, and `error_value` (a miette report flattened).
- `src/ui.rs` is the sink: `status`, `detail` and `warn` become events, `ui::Progress` draws a
  bar or emits `progress`, `ui::run` runs an upstream tool (inherit, or pipe into `log`), and
  `ui::failed_output` turns a failed step's captured output into `log` events.
- `src/lib.rs` emits `start`, refuses the commands in "Not supported" (`refuse_json`), and
  ends every run with `json::finish`.
- tests/json.rs runs offline commands and checks the protocol on each: nothing on stderr,
  every line parses, `start` first, `result` last, exit code agrees.

## Later

- **Compiler diagnostics (phase 2).** GCC 15.2 (IDF 6.0's toolchain) keeps its text output and
  also writes SARIF with `-fdiagnostics-add-output=sarif`. By default the file goes to the
  working directory named after the source's base name, so two `main.c` overwrite each other;
  `-dumpbase <object path>` places it beside the object file (checked 2026-12-05 with
  `riscv32-esp-elf-gcc` 15.2.0). That value differs per compile, so it needs a compiler
  launcher (`CMAKE_<LANG>_COMPILER_LAUNCHER`) that adds both flags, kept always on so
  toggling `--json` does not rebuild everything, and chained with ccache when IDF enables it.
  `idf build --json` then reads the SARIF files of the objects that were rebuilt and emits
  `diagnostic` events.
- **`idf monitor --expect <regex> --timeout <s>`.** A thin wrapper that writes
  esp-idf-monitor's stdin commands, so agents need not know its command syntax. Independent
  of `--json`.
- **`idf serve`.** JSON-RPC 2.0 over stdio for a GUI. Requests name a command and its
  arguments; notifications carry the events above; the response is the `result`. Adds what a
  one-shot CLI cannot do: cancellation, several requests at once, and a monitor whose serial
  lines stream as `serial` events and which takes esp-idf-monitor's commands (`reset`,
  `app-flash`, `send`).
