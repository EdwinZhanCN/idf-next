# `--json`: machine-readable output

**Status: proposal, not implemented.** When it is, this file becomes the reference for the
format, and the usage skill teaches it.

## Why

Agents and, later, a GUI need to read what `idf` did without parsing text written for people.
Today `idf` prints human status lines and progress bars on stderr, query results as free-form
text on stdout, and lets upstream tools write straight to the terminal. There is no JSON
output at all.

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
| `log` | A line from an upstream tool | `tool` (`"cmake"`, `"ninja"`, `"esptool"`, `"parttool"`, `"kconfgen"`, `"component-manager"`, `"uv"`, …), `stream` (`"stdout"` or `"stderr"`), `line` (without the line ending; `\r` also ends a line) |
| `artifact` | A file the command produced | `kind` (`"elf"`, `"app"`, `"bootloader"`, `"partition-table"`, `"map"`, `"image"`), `path`, `bytes` |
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
{"type":"result","ok":true,"exit_code":0,"elapsed_ms":8123,"data":{"build_dir":"/w/blink/build/esp32s3/dev"}}
```

### Errors

`error` is idf's miette diagnostic, flattened:

```json
{"type":"result","ok":false,"exit_code":1,"elapsed_ms":12,"error":{
  "message":"unknown field `bulid`, expected one of `project`, `config`, …",
  "help":null,
  "file":"/w/blink/idf.toml","line":5,"column":1,
  "causes":[],
  "data":null}}
```

- `file`, `line`, `column` come from the diagnostic's source and first label (1-based).
  They are null when the error is not about a file.
- `causes` lists the `wrap_err` context, outermost first.
- `data` is null, except for errors an agent can act on directly. In v1 that is only "several
  serial ports": `{"ports":[{"name":"/dev/cu.usbmodem2101","usb":"303a:1001","kind":"USB-Serial-JTAG"}]}`.
- A failed upstream step emits its captured output as `log` events before the result, as the
  human mode prints it before the error.
- Command-line usage errors (clap) produce a single `result` line with no `start`,
  `exit_code` 2 and `error.message` set to clap's message. `--json` is found by scanning argv
  before parsing.

## Upstream output

- Upstream processes get pipes for stdout and stderr. A reader thread per pipe splits lines on
  `\n` and `\r` and emits `log` events in arrival order.
- Visibility follows the human mode, so `--json` is as quiet as a normal run:
  - CMake configure, kconfgen, the component manager and uv: their lines are emitted only with
    `-v` or when the step fails (today they are shown only in those cases too).
  - Compile: `idf` sets `NINJA_STATUS` to a marker it chooses (a format ninja documents for
    exactly this), turns marked lines into `progress` events with `id` `"compile"`, and emits
    every other line (warnings, errors, linker output) as `log`. With `-v` the marked lines
    are also kept as `log`.
  - esptool, parttool and the other device tools: every line, live, as now.
- Colour stays off: the tools see pipes, not a terminal.

## Results per command

`data` for each command. Field lists are what v1 promises; more may be added.

| Command | `data` |
| --- | --- |
| `new`, `init` | `path`, `name`, `target`, `idf` |
| `add`, `remove` | `changed`: `[{name, requirement}]` written to idf.toml |
| `update`, `tree` | `idf` (version), `direct` (names), `components`: `[{name, version, source, requires: [names]}]`, flat, no repetition |
| `target list` | `current` (or null), `chips` |
| `target set` | `previous`, `target` |
| `config get` | `key`, `kind` (`bool`/`int`/`hex`/`string`/`choice`), `value` (for a choice: the selected option's name) |
| `config set` | `set`: `[{key, value, previous, table}]` (`table` is `"config"` or `"profile.<p>.config"`) |
| `config diff` | `own`, `derived`: `[{key, value, default, note}]`; `already_default`: keys |
| `config explain` | `name`, `kind`, `range`, `menu` (path), `value`, `from` (where the value comes from), `help`, `depends_on`, `selected_by`, `implied_by` |
| `build` | `build_dir`, `elf`, `app` (artifacts are also events) |
| `flash` | `port`, `baud`, `targets` (the build targets run, e.g. `["app-flash"]`) |
| `erase` | `port`, `what` (`"all"`, `{partition}` or `{offset, size}`) |
| `image` | `format`, `path`, `bytes` |
| `clean` | `removed`: paths |
| `sdk list` | `[{version, path, complete, supported, python, used_by_project}]` |
| `sdk install`, `sdk use`, `sdk remove` | `version`, `path` |
| `sdk path` | `path` |
| `env` | `vars` (object), `path` (directories prepended to PATH) |
| `doctor` | `checks`: `[{section, status ("ok"/"warning"/"fail"), message, hint}]`, `failures`, `warnings` |

### Not supported

Each returns an error result, exit code 2, with this `help`:

| Command | Instead |
| --- | --- |
| `monitor`, `run` | `idf --json flash`, then drive `idf monitor` through stdin (`expect`, `exit`) |
| `config menu` | `config set`, `config explain` |
| `debug`, `native` | none: interactive or pure passthrough |
| `size`, `coredump`, `efuse`, `secure` | the tool's own JSON, e.g. `idf size -- --format json2`, `idf efuse summary --format json` |
| `completions` | none |

## Implementation plan

1. **Output sink in `ui`.** A global mode, human or JSON. `status`, `detail` and `warn` become
   events in JSON mode (one place covers all 57 call sites). Progress bars go through a small
   `ui::Progress` wrapper instead of bare indicatif handles (6 call sites), which draws a
   bar or emits `progress` events.
2. **Errors.** `main` renders the final `miette::Report` as a `result` event, computing
   line and column from the diagnostic's source and labels. Pre-scan argv for `--json` so clap
   errors are JSON too.
3. **One process helper.** `ui::run(cmd, tool, visibility)` replaces the ad hoc
   `status()` / `output()` calls in `build.rs`, `commands/device.rs`, `deps.rs`,
   `kconfig.rs`, `python.rs` and `net.rs`: inherit or capture in human mode as now, pipe and
   emit `log` in JSON mode. `monitor`'s exec path is untouched (it is refused in JSON mode).
4. **Results.** Commands that print to stdout today (`config`, `tree`, `doctor`, `env`,
   `sdk list/path`, `target list`) are split into a function that returns a serde type and a
   renderer for people. Action commands return a small result type too. The dispatch in
   `lib.rs` matches every `Command` variant, so the compiler forces a decision for each new
   command: a result type or an explicit refusal.
5. **Tests.** CLI tests run offline commands with `--json` and check that every line parses,
   the first is `start` and the last is `result`. insta snapshots of `data` for commands that
   work on fixtures (`target list`, `config get/diff` on a configured fixture, `sdk list` on an
   empty home, idf.toml errors with line and column).
6. **Docs and skill.** This file becomes the reference. The skill teaches agents to use
   `--json` and read the last line, including `error.help`.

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

## Open questions

- `--json` or `--format json`? `--json` is shorter and has no other values to grow into; cargo's
  `--message-format` exists because it has several JSON flavours.
- Should `log` lines of a successful configure be dropped entirely, or kept behind `-v` as
  proposed? A GUI may want them all the time.
- Should artifacts list every image in `flasher_args.json` (otadata, data partitions), or
  only the app, bootloader and partition table?
