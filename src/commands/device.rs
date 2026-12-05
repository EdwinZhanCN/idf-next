//! `idf flash`, `run`, `monitor`, `erase` and `image`, through the SDK's own
//! `idf.py` wherever it has the command (`flash`, `app-flash`, `erase-flash`,
//! `merge-bin`, `uf2`, `dfu`), so they always match the SDK in use. The
//! monitor's command line also comes from idf.py (see `idf_py_capture.py`);
//! idf then runs it itself. idf never talks to the chip itself: it only picks
//! the port and the baud rate.

use crate::cli::{GlobalArgs, ImageFormat};
use crate::commands::build::{Prepared, build as build_project, prepare};
use crate::firmware::Sdkconfig;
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
    /// The `idf.py` actions for this selection.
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
    let mut cmd = p.build().idf_py();
    cmd.args(["-p", &port.name, "-b", &baud.to_string()])
        .args(sel.targets());
    run_tool(cmd, "idf.py flash", "esptool").map_err(|e| flash_hint(p, e))?;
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

/// esp-idf-monitor with the command line `idf.py monitor` builds for this
/// project, but `idf` instead of idf.py as the command it rebuilds with.
fn monitor_project(
    p: &Prepared,
    global: &GlobalArgs,
    port: &PortChoice,
    baud: Option<u32>,
    no_reset: bool,
) -> Result<()> {
    if !p.layout.dir().join("project_description.json").is_file() {
        return Err(miette::miette!(
            help = "Run `idf build` first.",
            "this project has not been built for {} ({})",
            p.layout.target,
            p.layout.profile
        ));
    }
    let b = p.build();
    let tmp = tempfile::tempdir().into_diagnostic()?;
    let script = tmp.path().join("idf_py_capture.py");
    let output = tmp.path().join("monitor.json");
    fsx::write(&script, include_str!("../idf_py_capture.py"))?;
    let mut cmd = Command::new(p.installed.python.python());
    b.env().apply(&mut cmd);
    cmd.arg(&script)
        .arg(&output)
        .arg("idf_monitor")
        .args(b.idf_py_args())
        .args(["-p", &port.name, "monitor"]);
    if let Some(baud) = baud {
        cmd.args(["-b", &baud.to_string()]);
    }
    if no_reset {
        cmd.arg("--no-reset");
    }
    crate::build::run_captured(cmd, "idf.py monitor", "idf.py")?;
    let captured: Captured = serde_json::from_str(&fsx::read_to_string(&output)?)
        .into_diagnostic()
        .wrap_err("reading the monitor command idf.py chose")?;
    let args = with_rerun(captured.args, &rerun_command(p, global, port));
    let (program, args) = args
        .split_first()
        .ok_or_else(|| miette::miette!("idf.py chose an empty monitor command"))?;
    let mut cmd = Command::new(program);
    b.env().apply(&mut cmd);
    cmd.current_dir(&captured.cwd)
        .envs(&captured.env)
        .args(args);
    hand_over(cmd)
}

/// A tool's command line as `idf_py_capture.py` writes it.
#[derive(serde::Deserialize)]
struct Captured {
    args: Vec<String>,
    cwd: PathBuf,
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
}

/// `args` with the value of `-m` (what the monitor runs to rebuild) replaced.
fn with_rerun(mut args: Vec<String>, rerun: &str) -> Vec<String> {
    match args.iter().position(|a| a == "-m") {
        Some(i) if i + 1 < args.len() => args[i + 1] = rerun.to_owned(),
        _ => args.extend(["-m".to_owned(), rerun.to_owned()]),
    }
    args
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
    if let (EraseWhat::All, Tools::Project(p)) = (&what, &tools) {
        return erase_project(p, global, baud);
    }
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

/// `idf.py erase-flash`, which takes esptool's reset modes from the build.
fn erase_project(p: &Prepared, global: &GlobalArgs, baud: Option<u32>) -> Result<()> {
    let generated = crate::build::generate(&p.project, &p.layout)?;
    p.build().configure(&generated)?;
    let port = serial::select_port(global.port.as_deref(), global.no_input)?;
    let baud = baud.unwrap_or(serial::DEFAULT_FLASH_BAUD).to_string();
    ui::status("Erasing", "the entire flash");
    let mut cmd = p.build().idf_py();
    cmd.args(["-p", &port.name, "-b", &baud, "erase-flash"]);
    run_tool(cmd, "idf.py erase-flash", "esptool")?;
    crate::json::set_data(&serde_json::json!({"port": port.name, "what": "all"}));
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
            let file = out.clone().unwrap_or_else(|| dir.join("merged-binary.bin"));
            let mut cmd = p.build().idf_py();
            cmd.arg("merge-bin").arg("-o").arg(&file);
            run_tool(cmd, "idf.py merge-bin", "esptool")?;
            file
        }
        ImageFormat::Uf2 | ImageFormat::Dfu => {
            let (target, name) = match format {
                ImageFormat::Uf2 => ("uf2", "uf2.bin"),
                _ => ("dfu", "dfu.bin"),
            };
            let mut cmd = p.build().idf_py();
            cmd.arg(target);
            let what = format!("idf.py {target}");
            run_tool(cmd, &what, if target == "dfu" { "mkdfu" } else { "mkuf2" })?;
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
            help = "Run it inside a project, or install an SDK with `idf sdk install 6.1`.",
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

    #[test]
    fn rerun_replaces_idf_py() {
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            with_rerun(
                args(&["py", "mon", "-p", "x", "-m", "'py' 'idf.py'", "--no-reset"]),
                "'idf'"
            ),
            args(&["py", "mon", "-p", "x", "-m", "'idf'", "--no-reset"])
        );
        assert_eq!(
            with_rerun(args(&["py"]), "'idf'"),
            args(&["py", "-m", "'idf'"])
        );
    }
}
