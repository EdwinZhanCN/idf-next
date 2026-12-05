# JSON output (`--json`)

`idf --json <command>` writes NDJSON to stdout: one JSON object per line, and nothing on
stderr. It works with every command except the interactive ones listed at the end. It implies
`--no-input`. Exit codes are the same as without it.

## Reading it

- The **last line** is always `{"type":"result", ...}`. Read that first:
  - `ok`: true or false. It always agrees with the exit code.
  - `exit_code`: 0 on success, 1 on failure, 2 for a usage error or a command that does not
    support `--json`.
  - `data`: the command's result when `ok` (see below).
  - `error`: when not `ok`. Its fields are `message`, `help` (what to do next), `file`,
    `line`, `column` and `label` (for errors in a file such as idf.toml), `causes`, and
    `data`.
- The first line is `{"type":"start", ...}`, with `command`, `project`, `target` and
  `profile`. A command-line usage error prints only the `result` line.
- `type` is always the first key. Ignore event types and fields you don't know; new ones may
  appear.

```sh
idf --json config get FREERTOS_HZ | tail -n 1
# {"type":"result","data":{"key":"FREERTOS_HZ","kind":"int","value":100},"elapsed_ms":80,"exit_code":0,"ok":true}
```

## Events before the result

| `type` | Fields |
| --- | --- |
| `status` | `verb` (`"Building"`, `"Flashing"`, …), `message`, `detail` |
| `warning` | `message` |
| `progress` | `id`, `label`, `done`, `total` (or null), `unit` (`"bytes"`/`"items"`), `finished`. `id` `"compile"` is the build. |
| `log` | `tool` (`"ninja"`, `"cmake"`, `"esptool"`, …), `stream`, `line`: one line of an upstream tool's output, unparsed |
| `artifact` | `kind` (`"bootloader"`, `"partition-table"`, `"app"`, `"elf"`, `"map"`, `"image"`), `path`, `bytes` |

**Compiler errors and warnings are `log` lines from `ninja`**, in GCC's usual
`file:line:col: error: ...` form. When a build fails, look at the `log` lines before the
result.

Output that `idf` hides normally (CMake configure, the component manager) is hidden in JSON
mode too. It appears as `log` events when the step fails, or always with `-v`.

## `data` per command

| Command | `data` |
| --- | --- |
| `new`, `init` | `path`, `name`, `target`, `idf` |
| `add` | `added`: `[{name, requirement, version}]` |
| `remove` | `removed`: names |
| `update` | `updated`: `[{name, from, to}]`, `added`: `[{name, version}]` |
| `tree` | `idf`, `direct` (names), `components`: `[{name, version, source, requires}]` |
| `target list` | `current`, `chips` |
| `target set` | `previous`, `target` |
| `config get` | `key`, `kind` (`bool`/`int`/`hex`/`string`/`choice`), `value` (hex as a string like `"0x8000"`; for a choice, the selected option) |
| `config set` | `set`: `[{key, value, previous, table}]` |
| `config diff` | `own`, `derived`: `[{key, value, default, note}]`, `already_default` |
| `config explain` | `name`, `kind`, `value`, `help`, `rows`: `[{label, text}]`; a choice adds `options`: `[{name, title, selected, default}]` |
| `build` | `build_dir`, `elf`, `app` |
| `flash` | `port`, `baud`, `targets` |
| `erase` | `port`, `what` |
| `image` | `format`, `path`, `bytes` |
| `clean` | `removed`: paths |
| `sdk list` | `sdks`: `[{version, path, complete, supported, python, used_by_project}]` |
| `sdk install`, `sdk use` | `version`, `path`, `python` |
| `sdk remove`, `sdk path` | `version`, `path` |
| `env` | `vars`, `path` |
| `doctor` | `checks`: `[{section, status, message, hint}]`, `failures`, `warnings`. With failures the result is an error, and the checks are in `error.data`. |

## Errors an agent can act on

- **Several boards connected**: `error.data.ports` lists them as `[{name, usb, kind}]`.
  Retry with `-p <name>`.
- **idf.toml errors**: `error.file`, `error.line`, `error.column` and `error.label` point at
  the exact place.
- Follow `error.help` when it is set; it names the fix or the command to run.

## Not supported

These return an error result with exit code 2 and a `help` saying what to use instead:

- `monitor`, `run`: use `idf --json flash`, then drive `idf monitor` through stdin (see
  SKILL.md).
- `config menu`: use `config set` and `config explain`.
- `size`: `idf size -- --format json2` gives esp-idf-size's own JSON.
- `efuse`: espefuse's own JSON, e.g. `idf efuse summary --format json`.
- `coredump`, `secure`, `debug`, `native`, `completions`: run them without `--json`.
