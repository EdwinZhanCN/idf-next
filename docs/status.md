# What has been verified, and what has not

All phases P0–P5 are complete (2026-11-13 → 11-20); v0.1.0 tagged 2026-11-21.
Verification host: macOS arm64 (M-series). SDKs: ESP-IDF v6.0.3; v6.1.1 since 2026-12-05.
**Only board ever tested: ESP32-P4 rev v1.3, USB-Serial-JTAG, 16 MB flash.**

Add a line here whenever something is verified for real; say on what.

## Verified

| Area | How |
| --- | --- |
| Distribution | `uv tool install` of the macOS arm64 wheel → `idf --version` correct, `uv` beside `idf`. CI repeats this on macOS arm64 and Linux x86_64 (aarch64 is cross-built, not run). |
| SDK reproducibility | `idf sdk remove 6.0.3` then `idf --offline --locked sdk install`: 50,559 files byte-identical to before, `idf.lock` unchanged. |
| Build | Of IDF v6.0.3's 458 examples, 195 convert directly to idf.toml layout (192 need the component manager, 63 have custom CMake). 33 sampled across esp32/s3/c6/h2/p4 built with `--offline --locked`; project dirs stayed clean. `security/nvs_encryption_hmac` needs `NVS_SEC_HMAC_EFUSE_KEY_ID = 0`, as upstream requires. |
| Device commands (upstream calls) | Without hardware, IDF 6.0.3, esp32p4 project (2026-12-05): esptool's command line for `flash`, `flash --app`, `flash --bootloader` and `erase` is identical to `idf native flash / app-flash / bootloader-flash / erase-flash`; esp-idf-monitor's arguments match `idf native monitor` up to `-m`; `idf -C … -t … --profile … -p … app-flash` (monitor's Ctrl+T command) parses. |
| Image | `idf image --format bin / uf2 / dfu` byte-identical to `idf native merge-bin / uf2 / dfu`, DFU also with `ESP_DFU_PART_SIZE=0x10000` (2026-12-05, upstream tools since the switch from espflash). |
| Device commands on hardware | 2026-12-05, ESP32-P4 **v1.0** through a CH343 bridge (1a86:55d3), IDF 6.0.3, esp-idf-monitor 1.10.0. Flashing a default build is refused by esptool before writing (image needs v3.1+) and idf's hint names `ESP32P4_SELECTS_REV_LESS_V3`; with it set: `flash`, `flash --bootloader --partition-table`, `flash --app` write; `run` boots (esptool's reset, then the monitor's: the first boot is cut short, the second is clean, as with idf.py); a panic decodes to `crash_here main.c:8` / `app_main main.c:20`; `monitor --no-reset` attaches mid-output; without a tty, stdin `expect`/`app-flash`/`exit` work (`app-flash` rebuilds through `idf … app-flash` and the new firmware runs), `timeout` stops it cleanly with no process left; in a pty, Ctrl+T Ctrl+R resets and Ctrl+] exits 0; outside a project `monitor` runs undecoded; `erase` (whole chip) and `erase --region 0x9000 24K` work; `erase --partition nvs` works at 460800 with the build's partition table (reading the table from the board failed at 460800, see limitations); a missing partition fails without connecting; an unbuilt project is refused. |
| User config | `port` precedence verified; `flash_baud = 115200` confirmed on board. |
| Config | `config set` and `config menu` changed partition offset (0x9000), flash size (16 MB), tick rate, log level, release optimisation; flashed to P4, boot log confirmed; project dir still clean. |
| Dependencies | Registry (`espressif/led_strip`, `espressif/button`), git (`idf-extra-components` `pid_ctrl` subdir) and path deps built and ran on P4; no `managed_components`/`dependencies.lock` in project. |
| size | `--format json2` identical to `idf native size`. |
| secure | Offline keygen/sign/verify identical to direct `espsecure`. |
| efuse | `--virt` summary identical, virtual burn works; real chip: read-only `summary` on P4 only. Never burned a real eFuse. |
| debug | 2026-12-05, P4 **v1.0** built-in USB-Serial-JTAG, IDF 6.0.3's OpenOCD, no `[debug]`: SDK default `-f board/esp32p4-builtin.cfg`, GDB connects, stops at `app_main`, a software breakpoint in flash (`break crash_here`) hits, no OpenOCD errors, nothing left running after `quit`. `[debug] openocd` with `-c 'adapter speed 5000'` reaches OpenOCD (5000 kHz) and `OPENOCD_COMMANDS` overrides it (3000 kHz). Earlier, on a P4 v1.3, GDB was refused until `-c 'gdb_memory_map disable'` was added (OpenOCD's flash stub faulted at `0x43ff8000`); not rechecked on v1.3, and v1.0 does not need it. |
| Device commands on P4 v3 | 2026-12-05, ESP32-P4 **v3.2** (self-made board, CH343 bridge), fresh `idf new` project with default config (no `ESP32P4_SELECTS_REV_LESS_V3`): `idf run` flashes (esptool accepts the image), clean boot after the monitor's reset, panic decodes including ROM frames (`_vfiprintf_r in ROM`, rev300 ROM ELF), reboot followed. No JTAG on that board, so `debug` untested on v3. |
| Device commands over USB-Serial-JTAG | 2026-12-05, same P4 v1.0 through its USB-Serial-JTAG (303a:1001): `idf run` flashes, the monitor's reset (`CHIP_USB_UART_RESET`) gives a clean boot, a panic decodes and the reboot after it is followed. |
| SDK-derived upstream calls | 2026-12-05, no board, esp32c6 project on **IDF 6.0.3 and 6.1.1 with the same code** (nothing 6.1-specific): `build`; `idf native -- size` right after it runs no CMake; `config get/set/diff/explain`, including after `set` removed build.ninja (saved kconfgen command) and the "has no effect" explanation; `add`/`tree`/`update`/`remove` with `espressif/led_strip`, and an unknown component shows only the manager's message; `image --format bin/uf2`; with `-p /dev/no-such-port`: `flash` reaches esptool through `idf.py flash`, `erase` through `idf.py erase-flash`, `monitor` execs esp-idf-monitor with the command line idf.py built (6.1's order included) and `-m` pointing at idf. `cargo test` with 6.1.1 installed (eFuse lists checked against its espefuse). On 6.1.1 in a pty, `config menu` opens 6.1's new menuconfig through `idf.py menuconfig`; quitting with save of an unchanged configuration reports "Unchanged", `idf.toml` is untouched and the next build succeeds (editing an option inside it not tried). |
| `--json` | 2026-12-05, esp32p4 project, IDF 6.0.3, no board: `build` (warning shown as ninja `log` lines, `compile` progress, five artifacts; a compile error gives the GCC lines as `log` then `ok:false`), `config get/set/diff/explain`, `doctor`, `env`, `sdk list` each end in one `result` with nothing on stderr. On the P4 v3.2 board (CH343): `--json flash` writes (esptool's lines as `log`, `data` `{port, baud, targets}`), `--json erase --region 0x9000 4K` works; flashing a build that selects `ESP32P4_SELECTS_REV_LESS_V3` is refused by esptool and `error.help` says to remove the key. tests/json.rs covers the offline commands, usage errors and refusals. |

## Not verified

- Any board since device commands and `config menu` went through the SDK's `idf.py`
  (2026-12-05): `flash`, `run`, `erase`, `monitor` (command line from `idf.py monitor`),
  `config menu` (`idf.py menuconfig`). Checked only up to the tool opening a missing port.
- IDF 6.0.3 with `config menu` since the switch to `idf.py menuconfig` (6.1.1 checked).
- Device commands on P4 v1.3, and `idf debug` on P4 v1.3 / v3, since the switch to esptool,
  esp-idf-monitor and `[debug] openocd`.
- FTDI / ESP-Prog debugging through `[debug] openocd`.
- Any real chip other than the P4 for flash, monitor, debug, efuse.
- `--json` with `image`, `erase --partition`, and `add`/`update` against the registry.
- `coredump` on a real dump (only argument assembly checked).
- Linux hosts beyond CI's `idf --version`.

## Known limitations

Device
- `idf monitor` does not expose `idf.py monitor`'s `--print-filter`, `--timestamps`,
  `--encrypted` or color options (Ctrl+T in the monitor still works, including log to file).
- Outside a project, `idf erase --partition` reads the table from the board with esptool
  `read-flash`, which fails at 460800 on the P4 v1.0 + CH343 board ("Invalid head of packet",
  also when calling esptool directly; writing at 460800 works). `-b 115200` works there.
- A failed flash no longer explains a chip/image mismatch itself; esptool's message is shown,
  plus the `ESP32P4_SELECTS_REV_LESS_V3` hint for esp32p4.
- Killing `idf native … monitor` leaves idf.py's child running (Ctrl+C in a terminal is fine).

Build
- `EMBED_FILES` / `EMBED_TXTFILES` and custom CMake for `main` cannot be expressed in idf.toml.
- Running upstream Python writes `__pycache__` into the shared SDK dir.
- The bootloader subproject reruns CMake after sdkconfig changes and its output leaks into
  `idf build` (idf.py does the same).

Config
- `config menu` shows the Kconfig deprecation NOTEs idf.py prints about the SDK's own files.
- `config set` checks only the value being set; knock-on changes show only in `config diff`.
- Symbols with a hidden prompt (e.g. `ESP_CONSOLE_UART_BAUDRATE` behind
  `ESP_CONSOLE_UART_CUSTOM`) are written with a warning, not refused.

Dependencies
- First configure of a fresh build dir needs network (no `manifest_hash` → solve). True offline
  needs a ported resolver or computing `manifest_hash`.
- `add`/`update`/`remove` solve through a full CMake configure (a few seconds more than calling
  the manager directly, the price of using the SDK's own arguments).
- With `targets`-limited deps, `idf.lock` is the union over chips; entries are never pruned on chip switch.
- The manager's git cache breaks on `file://` repos (`not a tree object`); https is fine.

Platform
- Hosts: macOS arm64, Linux x86_64, Linux aarch64. Anything else: `unsupported host`.
- Build System v2 (preview in IDF 6.0) is not used; stay on v1 until it is stable.

## Open questions

- Should user components' options live in idf.toml (translated to Kconfig) or keep their own
  Kconfig files? Today `src/Kconfig*` and components' own Kconfig both work.
- Which chips to support by default? Any `esp32*` name is accepted; `chip::KNOWN_CHIPS` lists
  IDF 6.1's non-preview chips. This decides the test matrix.
- The terminal logo uses the Espressif trademark: confirm the press kit guidelines allow it in a
  wheel published to PyPI.
