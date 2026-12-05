//! `idf flash`, `run`, `monitor`, `erase` and `image`, done the way idf.py
//! does them. Flashing and image export run the build's own CMake targets
//! (`flash`, `app-flash`, `uf2`, `dfu`, …), which call esptool and friends
//! with the arguments the build system chose; the monitor is esp-idf-monitor
//! with the arguments `idf.py monitor` passes. idf never talks to the chip
//! itself: it only picks the port and the baud rate.

use crate::cli::{GlobalArgs, ImageFormat};
use crate::commands::build::{Prepared, build as build_project, prepare};
use crate::firmware::{ProjectDescription, Sdkconfig};
use crate::manifest::ByteSize;
use crate::project::Project;
use crate::sdk::{Ctx, Environment, Installed};
use crate::serial::{self, PortChoice};
use crate::{fsx, ui};
use miette::{IntoDiagnostic, Result, WrapErr, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Which images `idf flash` writes; none set means all of them.
#[derive(Debug, Clone, Copy, Default)]
pub struct Selection {
    pub app: bool,
    pub bootloader: bool,
    pub partition_table: bool,
}

impl Selection {
    /// The build targets `idf.py` runs for this selection.
    fn targets(&self) -> Vec<&'static str> {
        let picked: Vec<&str> = [
            (self.app, "app-flash"),
            (self.bootloader, "bootloader-flash"),
            (self.partition_table, "partition-table-flash"),
        ]
        .into_iter()
        .filter_map(|(on, t)| on.then_some(t))
        .collect();
        if picked.is_empty() {
            vec!["flash"]
        } else {
            picked
        }
    }
}

// ----------------------------------------------------------------- flash ---

pub fn flash(ctx: &Ctx, global: &GlobalArgs, sel: Selection, baud: Option<u32>) -> Result<()> {
    let p = build_project(ctx, global, "flash")?;
    let port = serial::select_port(global.port.as_deref(), global.no_input)?;
    flash_built(&p, &port, sel, baud)
}

pub fn run(ctx: &Ctx, global: &GlobalArgs, baud: Option<u32>) -> Result<()> {
    let p = build_project(ctx, global, "run")?;
    let port = serial::select_port(global.port.as_deref(), global.no_input)?;
    // `idf.py flash monitor`: esptool resets into the application when the
    // write is done, and the monitor resets once more as it starts. `-b` is
    // for flashing only; the monitor uses the console's baud rate.
    flash_built(&p, &port, Selection::default(), baud)?;
    monitor_project(&p, global, &port, None, false)
}

fn flash_built(p: &Prepared, port: &PortChoice, sel: Selection, baud: Option<u32>) -> Result<()> {
    let baud = baud.unwrap_or(serial::DEFAULT_FLASH_BAUD);
    ui::status("Flashing", format!("{} at {baud} baud", port.describe()));
    for target in sel.targets() {
        // What `idf.py flash` does: run the build's target with the port and
        // baud rate in ESPPORT and ESPBAUD, which run_serial_tool.cmake
        // hands to esptool.
        let mut cmd = p.build().tool("cmake")?;
        cmd.arg("--build")
            .arg(p.layout.dir())
            .arg("--target")
            .arg(target)
            .env("ESPPORT", &port.name)
            .env("ESPBAUD", baud.to_string());
        run_tool(cmd, target, "esptool").map_err(|e| flash_hint(p, e))?;
    }
    crate::json::set_data(&serde_json::json!({
        "port": port.name,
        "baud": baud,
        "targets": sel.targets(),
    }));
    Ok(())
}

/// esptool refuses images built for ESP32-P4 v3 on an earlier chip, and IDF
/// builds for v3 unless told otherwise: say how to build for the others.
fn flash_hint(p: &Prepared, e: miette::Report) -> miette::Report {
    if p.layout.target.as_str() != "esp32p4" {
        return e;
    }
    let config = Sdkconfig::load(&p.layout.sdkconfig()).unwrap_or_default();
    let help = if config.is_set("ESP32P4_SELECTS_REV_LESS_V3") {
        "If esptool says the image requires an earlier chip revision: idf.toml sets \
         `ESP32P4_SELECTS_REV_LESS_V3`, which builds for ESP32-P4 before v3. For a v3 chip, remove it \
         from [config]."
    } else {
        "If esptool says this chip's revision is not supported: IDF builds for ESP32-P4 v3.x \
         unless told otherwise. For an earlier chip, add `ESP32P4_SELECTS_REV_LESS_V3 = true` \
         to [config] in idf.toml."
    };
    miette::miette!(help = help, "{e}")
}

// --------------------------------------------------------------- monitor ---

pub fn monitor(ctx: &Ctx, global: &GlobalArgs, baud: Option<u32>, no_reset: bool) -> Result<()> {
    let port = serial::select_port(global.port.as_deref(), global.no_input)?;
    if Project::discover(global.project.as_deref())?.is_some() {
        let p = prepare(ctx, global, "monitor")?;
        return monitor_project(&p, global, &port, baud, no_reset);
    }
    // Outside a project there is no ELF to decode with: just the port.
    let installed = installed_sdk(ctx)?;
    let mut args = vec![
        "-p".to_owned(),
        port.name.clone(),
        "-b".to_owned(),
        baud.unwrap_or(115_200).to_string(),
    ];
    if no_reset {
        args.push("--no-reset".to_owned());
    }
    let mut cmd = Command::new(installed.python.python());
    installed.environment().apply(&mut cmd);
    cmd.arg("-m").arg("esp_idf_monitor").args(args);
    hand_over(cmd)
}

/// `idf.py monitor`, argument for argument (see `serial_ext.py`).
fn monitor_project(
    p: &Prepared,
    global: &GlobalArgs,
    port: &PortChoice,
    baud: Option<u32>,
    no_reset: bool,
) -> Result<()> {
    let dir = p.layout.dir();
    let desc = ProjectDescription::load(&dir).map_err(|_| {
        miette::miette!(
            help = "Run `idf build` first.",
            "this project has not been built for {} ({})",
            p.layout.target,
            p.layout.profile
        )
    })?;
    let config = Sdkconfig::load(&p.layout.sdkconfig()).unwrap_or_default();
    let baud = [
        baud.map(|b| b.to_string()),
        std::env::var("IDF_MONITOR_BAUD").ok(),
        std::env::var("MONITORBAUD").ok(),
    ]
    .into_iter()
    .flatten()
    .find(|b| !b.is_empty());
    let args = monitor_args(&MonitorArgs {
        desc: &desc,
        config: &config,
        port: &port.name,
        baud,
        elfs: elfs(&dir, &dir.join(&desc.app_elf)),
        no_reset,
        rerun: rerun_command(p, global, port),
    });

    let mut cmd = Command::new(p.installed.python.python());
    p.build().env().apply(&mut cmd);
    cmd.current_dir(p.layout.project_dir())
        .arg("-m")
        .arg("esp_idf_monitor")
        .args(args);
    hand_over(cmd)
}

struct MonitorArgs<'a> {
    desc: &'a ProjectDescription,
    config: &'a Sdkconfig,
    port: &'a str,
    /// `-b`, IDF_MONITOR_BAUD or MONITORBAUD; else the console's.
    baud: Option<String>,
    elfs: Vec<String>,
    no_reset: bool,
    rerun: String,
}

/// The arguments `idf.py monitor` gives esp-idf-monitor, in its order
/// (`serial_ext.py`, `monitor()`).
fn monitor_args(a: &MonitorArgs) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-p".into(),
        a.port.into(),
        "-b".into(),
        a.baud
            .clone()
            .unwrap_or_else(|| a.desc.monitor_baud.clone()),
        "--toolchain-prefix".into(),
        a.desc.monitor_toolprefix.clone(),
    ];
    if let Some(v) = a.config.get("ESP_COREDUMP_DECODE") {
        args.extend(["--decode-coredumps".into(), v.into()]);
    }
    args.extend(["--target".into(), a.desc.target.clone()]);
    if let Some(rev) = a.desc.min_rev.as_ref().filter(|r| !r.is_empty()) {
        args.extend(["--revision".into(), rev.clone()]);
    }
    if a.config
        .get("IDF_TARGET_ARCH_RISCV")
        .is_some_and(|v| !v.is_empty())
    {
        args.extend(["--decode-panic".into(), "backtrace".into()]);
    }
    args.extend(a.elfs.iter().cloned());
    if a.no_reset {
        args.push("--no-reset".into());
    }
    args.extend(["-m".into(), a.rerun.clone()]);
    args
}

/// Every ELF in the build directory, the application's first, as
/// `idf.py monitor` passes them.
fn elfs(dir: &Path, app: &Path) -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|x| x == "elf") {
                out.push(path);
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, &mut found);
    found.sort();
    if let Some(i) = found.iter().position(|f| f == app) {
        let app = found.remove(i);
        found.insert(0, app);
    }
    found.iter().map(|p| p.display().to_string()).collect()
}

/// What esp-idf-monitor runs, plus ` flash` or ` app-flash`, when asked to
/// rebuild and flash from inside it (Ctrl+T Ctrl+F / Ctrl+A). `idf.py`
/// passes itself; this is idf, on the same project, target, profile and port.
fn rerun_command(p: &Prepared, global: &GlobalArgs, port: &PortChoice) -> String {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("idf"));
    let mut parts = vec![
        exe.display().to_string(),
        "-C".to_owned(),
        p.project.root.display().to_string(),
        "-t".to_owned(),
        p.layout.target.as_str().to_owned(),
        "--profile".to_owned(),
        p.layout.profile.clone(),
        "-p".to_owned(),
        port.name.clone(),
    ];
    if global.offline {
        parts.push("--offline".to_owned());
    }
    if global.locked {
        parts.push("--locked".to_owned());
    }
    // Quoted the way idf.py quotes its own command line for the monitor.
    parts
        .iter()
        .map(|a| format!("'{a}'"))
        .collect::<Vec<_>>()
        .join(" ")
}

// ----------------------------------------------------------------- erase ---

/// What `idf erase` erases.
pub enum EraseWhat {
    All,
    Partition(String),
    Region(ByteSize, ByteSize),
}

const SECTOR: u64 = 0x1000;

pub fn erase(ctx: &Ctx, global: &GlobalArgs, what: EraseWhat, baud: Option<u32>) -> Result<()> {
    if let EraseWhat::Region(offset, size) = &what {
        check_region(offset.0, size.0)?;
    }
    let tools = Tools::load(ctx, global, "erase")?;
    let table_file = match &what {
        EraseWhat::Partition(_) => tools.partition_table()?,
        _ => None,
    };
    let port = serial::select_port(global.port.as_deref(), global.no_input)?;
    let baud = baud.unwrap_or(serial::DEFAULT_FLASH_BAUD).to_string();

    let data = serde_json::json!({
        "port": port.name,
        "what": match &what {
            EraseWhat::All => serde_json::json!("all"),
            EraseWhat::Partition(name) => serde_json::json!({"partition": name}),
            EraseWhat::Region(offset, size) => serde_json::json!({
                "offset": format!("{:#x}", offset.0),
                "size": format!("{:#x}", size.0),
            }),
        },
    });
    let mut cmd = Command::new(tools.installed().python.python());
    tools.env().apply(&mut cmd);
    let erased = match &what {
        EraseWhat::All | EraseWhat::Region(..) => {
            // The command the build's `erase-flash` target runs, with
            // erase-region in its place for a region.
            cmd.args(["-m", "esptool"]);
            if let Some(target) = tools.target() {
                cmd.args(["--chip", target]);
            }
            cmd.args(["-p", &port.name, "-b", &baud]);
            match &what {
                EraseWhat::Region(offset, size) => {
                    ui::status("Erasing", format!("{:#x} bytes at {:#x}", size.0, offset.0));
                    cmd.arg("erase-region")
                        .arg(format!("{:#x}", offset.0))
                        .arg(format!("{:#x}", size.0));
                }
                _ => {
                    ui::status("Erasing", "the entire flash");
                    cmd.arg("erase-flash");
                }
            }
            run_tool(cmd, "esptool", "esptool")
        }
        EraseWhat::Partition(name) => {
            // parttool.py, as the build's `erase-otadata` target runs
            // otatool.py: with the build's partition table. Outside a
            // project parttool reads the table from the board.
            let config = tools.sdkconfig();
            let table = config
                .get("PARTITION_TABLE_OFFSET")
                .unwrap_or("0x8000")
                .to_owned();
            cmd.arg(
                tools
                    .installed()
                    .sdk
                    .idf_path()
                    .join("components/partition_table/parttool.py"),
            )
            .args(["-p", &port.name, "-b", &baud]);
            if let (Some(before), Some(after)) = (
                config.get("ESPTOOLPY_BEFORE"),
                config.get("ESPTOOLPY_AFTER"),
            ) {
                cmd.arg("--esptool-args")
                    .arg(format!("before={before}"))
                    .arg(format!("after={after}"));
            }
            if let Some(file) = &table_file {
                cmd.arg("--partition-table-file").arg(file);
            }
            cmd.args(["--partition-table-offset", &table]).args([
                "erase_partition",
                "--partition-name",
                name,
            ]);
            ui::status("Erasing", format!("partition {name}"));
            run_tool(cmd, "parttool.py", "parttool")
        }
    };
    erased?;
    crate::json::set_data(&data);
    Ok(())
}

/// The ROM erases whole 4K sectors only; checked before connecting.
fn check_region(offset: u64, size: u64) -> Result<()> {
    if !offset.is_multiple_of(SECTOR) || !size.is_multiple_of(SECTOR) || size == 0 {
        bail!(
            "offset and size must be non-zero multiples of 4K (0x1000); got {offset:#x} and {size:#x}"
        );
    }
    if offset
        .checked_add(size)
        .is_none_or(|end| end > u64::from(u32::MAX) + 1)
    {
        bail!("{offset:#x}+{size:#x} is past the end of any flash");
    }
    Ok(())
}

// ----------------------------------------------------------------- image ---

pub fn image(
    ctx: &Ctx,
    global: &GlobalArgs,
    format: ImageFormat,
    output: Option<&Path>,
) -> Result<()> {
    let p = build_project(ctx, global, "image")?;
    let dir = p.layout.dir();
    let out = match output {
        Some(o) if o.is_absolute() => Some(o.to_owned()),
        Some(o) => Some(std::env::current_dir().into_diagnostic()?.join(o)),
        None => None,
    };
    if let Some(parent) = out.as_deref().and_then(Path::parent) {
        fsx::create_dir_all(parent)?;
    }
    let written = match format {
        ImageFormat::Bin => {
            // The build's `merge-bin` target runs exactly this, through
            // run_serial_tool.cmake, which would also print notes about
            // ports and baud rates that merging never uses.
            let file = out.clone().unwrap_or_else(|| dir.join("merged-binary.bin"));
            let mut cmd = Command::new(p.installed.python.python());
            p.build().env().apply(&mut cmd);
            cmd.current_dir(&dir)
                .args(["-m", "esptool", "--chip", p.layout.target.as_str()])
                .arg("merge-bin")
                .arg("-o")
                .arg(&file)
                .arg(format!("@{}", dir.join("flash_args").display()));
            run_tool(cmd, "esptool merge-bin", "esptool")?;
            file
        }
        ImageFormat::Uf2 | ImageFormat::Dfu => {
            let (target, name) = match format {
                ImageFormat::Uf2 => ("uf2", "uf2.bin"),
                _ => ("dfu", "dfu.bin"),
            };
            let mut cmd = p.build().tool("cmake")?;
            cmd.arg("--build").arg(&dir).arg("--target").arg(target);
            run_tool(cmd, target, if target == "dfu" { "mkdfu" } else { "mkuf2" })?;
            let built = dir.join(name);
            match &out {
                Some(o) => {
                    std::fs::copy(&built, o)
                        .into_diagnostic()
                        .wrap_err_with(|| {
                            format!("copying {} to {}", built.display(), o.display())
                        })?;
                    o.clone()
                }
                None => built,
            }
        }
    };
    let size = std::fs::metadata(&written).map(|m| m.len()).unwrap_or(0);
    let shown = written.strip_prefix(&p.project.root).unwrap_or(&written);
    ui::status(
        "Wrote",
        format!("{} ({})", shown.display(), ui::bytes(size)),
    );
    crate::json::artifact("image", &written);
    let format = match format {
        ImageFormat::Bin => "bin",
        ImageFormat::Uf2 => "uf2",
        ImageFormat::Dfu => "dfu",
    };
    crate::json::set_data(&serde_json::json!({"format": format, "path": written, "bytes": size}));
    Ok(())
}

// --------------------------------------------------------------- helpers ---

/// The SDK device commands run upstream tools from: the project's
/// (installed if needed), else the newest one installed.
enum Tools {
    Project(Box<Prepared>),
    Bare(Box<Installed>),
}

impl Tools {
    fn load(ctx: &Ctx, global: &GlobalArgs, command: &str) -> Result<Tools> {
        if Project::discover(global.project.as_deref())?.is_some() {
            return Ok(Tools::Project(Box::new(prepare(ctx, global, command)?)));
        }
        Ok(Tools::Bare(Box::new(installed_sdk(ctx)?)))
    }

    fn installed(&self) -> &Installed {
        match self {
            Tools::Project(p) => &p.installed,
            Tools::Bare(i) => i,
        }
    }

    fn env(&self) -> Environment {
        match self {
            Tools::Project(p) => p.build().env().clone(),
            Tools::Bare(i) => i.environment(),
        }
    }

    fn target(&self) -> Option<&str> {
        match self {
            Tools::Project(p) => Some(p.layout.target.as_str()),
            Tools::Bare(_) => None,
        }
    }

    /// The partition table the project's build flashes; none outside one.
    fn partition_table(&self) -> Result<Option<PathBuf>> {
        let Tools::Project(p) = self else {
            return Ok(None);
        };
        let file = p.layout.dir().join("partition_table/partition-table.bin");
        if !file.is_file() {
            return Err(miette::miette!(
                help =
                    "Run `idf build` first; the partition is found in the build's partition table.",
                "this project has not been built for {} ({})",
                p.layout.target,
                p.layout.profile
            ));
        }
        Ok(Some(file))
    }

    fn sdkconfig(&self) -> Sdkconfig {
        match self {
            Tools::Project(p) => Sdkconfig::load(&p.layout.sdkconfig()).unwrap_or_default(),
            Tools::Bare(_) => Sdkconfig::default(),
        }
    }
}

fn installed_sdk(ctx: &Ctx) -> Result<Installed> {
    crate::sdk::newest_installed(&ctx.home)?.ok_or_else(|| {
        miette::miette!(
            help = "Run it inside a project, or install an SDK with `idf sdk install 6.0`.",
            "outside a project this runs the tools of an installed SDK, and none is installed"
        )
    })
}

/// Run an upstream command with its output on the terminal.
fn run_tool(mut cmd: Command, what: &str, tool: &str) -> Result<()> {
    let status = ui::run(&mut cmd, tool, ui::Output::Shown)
        .into_diagnostic()
        .wrap_err_with(|| format!("running {what}"))?;
    if !status.success() {
        bail!("{what} failed");
    }
    Ok(())
}

/// Become the monitor: signals (Ctrl+C, a `timeout`'s SIGTERM) then reach
/// esp-idf-monitor itself, which shuts down cleanly on them, and no child is
/// left holding the port when idf is stopped.
#[cfg(unix)]
fn hand_over(mut cmd: Command) -> Result<()> {
    use std::os::unix::process::CommandExt;
    ui::detail("Running", format!("{cmd:?}"));
    let err = cmd.exec();
    Err(err)
        .into_diagnostic()
        .wrap_err("running esp_idf_monitor")
}

#[cfg(not(unix))]
fn hand_over(mut cmd: Command) -> Result<()> {
    ui::detail("Running", format!("{cmd:?}"));
    let status = cmd
        .status()
        .into_diagnostic()
        .wrap_err("running esp_idf_monitor")?;
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_maps_to_idf_py_targets() {
        assert_eq!(Selection::default().targets(), ["flash"]);
        let s = Selection {
            app: true,
            partition_table: true,
            ..Default::default()
        };
        assert_eq!(s.targets(), ["app-flash", "partition-table-flash"]);
    }

    #[test]
    fn region_must_be_whole_sectors() {
        assert!(check_region(0x9000, 0x6000).is_ok());
        assert!(check_region(0x9001, 0x1000).is_err());
        assert!(check_region(0x9000, 0).is_err());
        assert!(check_region(0xFFFF_F000, 0x2000).is_err());
    }

    /// What `idf.py monitor` ran for the esp32p4 hello project (IDF 6.0.3).
    #[test]
    fn monitor_args_match_idf_py() {
        let desc: ProjectDescription = serde_json::from_str(
            r#"{"target": "esp32p4", "app_elf": "hello.elf", "monitor_baud": "115200",
                "monitor_toolprefix": "riscv32-esp-elf-", "min_rev": "301"}"#,
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let sdkconfig = dir.path().join("sdkconfig");
        std::fs::write(&sdkconfig, "CONFIG_IDF_TARGET_ARCH_RISCV=y\n").unwrap();
        let config = Sdkconfig::load(&sdkconfig).unwrap();
        let mut a = MonitorArgs {
            desc: &desc,
            config: &config,
            port: "/dev/ttyACM0",
            baud: None,
            elfs: vec!["b/hello.elf".into(), "b/bootloader/bootloader.elf".into()],
            no_reset: false,
            rerun: "'idf'".into(),
        };
        let expected = "-p /dev/ttyACM0 -b 115200 --toolchain-prefix riscv32-esp-elf- \
                        --target esp32p4 --revision 301 --decode-panic backtrace \
                        b/hello.elf b/bootloader/bootloader.elf -m 'idf'";
        assert_eq!(monitor_args(&a).join(" "), expected);

        a.baud = Some("921600".into());
        a.no_reset = true;
        let got = monitor_args(&a).join(" ");
        assert!(got.starts_with("-p /dev/ttyACM0 -b 921600 "), "{got}");
        assert!(got.ends_with("bootloader.elf --no-reset -m 'idf'"), "{got}");
    }

    #[test]
    fn app_elf_comes_first() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("bootloader")).unwrap();
        for f in ["bootloader/bootloader.elf", "hello.elf"] {
            std::fs::write(dir.path().join(f), "").unwrap();
        }
        let got = elfs(dir.path(), &dir.path().join("hello.elf"));
        assert!(got[0].ends_with("hello.elf"));
        assert!(got[1].ends_with("bootloader.elf"));
    }
}
