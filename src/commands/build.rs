//! `idf build`, `idf clean` and `idf native`.

use crate::build::{self, Build, Layout};
use crate::cli::GlobalArgs;
use crate::commands::sdk::ensure_project;
use crate::project::Project;
use crate::sdk::{Ctx, Installed};
use crate::{fsx, ui};
use miette::{IntoDiagnostic, Result, WrapErr, bail};
use std::time::Instant;

/// Everything a build-dir command needs: project, SDK and layout.
pub struct Prepared {
    pub project: Project,
    pub installed: Installed,
    pub layout: Layout,
    /// Where the component manager keeps downloads (`~/.idf-next/components`).
    pub components_cache: std::path::PathBuf,
}

impl Prepared {
    pub fn build(&self) -> Build<'_> {
        Build::new(self.layout.clone(), &self.installed).with_var(
            "IDF_COMPONENT_CACHE_PATH",
            &self.components_cache.to_string_lossy(),
        )
    }
}

/// Load the project, make sure its SDK is installed, and pick target and
/// profile from the command line and `idf.toml`.
pub fn prepare(ctx: &Ctx, global: &GlobalArgs, command: &str) -> Result<Prepared> {
    let mut project = Project::require(global.project.as_deref(), command)?;
    let profile = global.profile_name();
    if !project.manifest.has_profile(profile) {
        bail!(
            help = "Built-in profiles are `dev` and `release`; others are declared as [profile.<name>] in idf.toml.",
            "no profile named `{profile}`"
        );
    }
    let target = build::target(&project.manifest, global.target.as_ref());
    let installed = ensure_project(ctx, &mut project, global.locked)?;
    let layout = Layout::new(&project.root, &target, profile);
    Ok(Prepared {
        project,
        installed,
        layout,
        components_cache: ctx.home.components(),
    })
}

/// Generate, configure and compile; returns the prepared build for `run`
/// and `flash` to continue with.
pub fn build(ctx: &Ctx, global: &GlobalArgs, command: &str) -> Result<Prepared> {
    let mut p = prepare(ctx, global, command)?;
    let started = Instant::now();
    let generated = build::generate(&p.project, &p.layout)?;
    let b = p.build();
    let configured = b.configure(&generated)?;
    drop(b);
    record_dependencies(&mut p, global.locked)?;
    if configured {
        crate::commands::config::check_build(&p)?;
    }
    let b = p.build();
    ui::status(
        "Building",
        format!(
            "{} for {} ({})",
            p.project.manifest.project.name.get_ref(),
            p.layout.target,
            p.layout.profile
        ),
    );
    b.compile()?;
    b.link_compile_commands()?;
    let image = match b.app_bin() {
        Some(bin) => {
            let size = std::fs::metadata(&bin).map(|m| m.len()).unwrap_or(0);
            let shown = bin.strip_prefix(&p.project.root).unwrap_or(&bin);
            format!("{} ({})", shown.display(), ui::bytes(size))
        }
        None => p.layout.dir().display().to_string(),
    };
    ui::status(
        "Finished",
        format!("{image} in {:.1}s", started.elapsed().as_secs_f64()),
    );
    Ok(p)
}

/// After a configure: merge what the component manager solved into `idf.lock`
/// (or fail under `--locked` if that would change it).
pub fn record_dependencies(p: &mut Prepared, locked: bool) -> Result<()> {
    let solved = if p.project.manifest.dependencies.is_empty() {
        Vec::new()
    } else if crate::deps::recorded(&p.layout) {
        return Ok(());
    } else {
        match crate::deps::read_solved(&p.build())? {
            Some(s) => s.locked(),
            None => return Ok(()),
        }
    };
    let Some(mut lock) = p.project.lock.clone() else {
        return Ok(());
    };
    if crate::deps::merge(&mut lock, &p.project.manifest, &solved) {
        if locked {
            bail!(
                help = "Run `idf update` (or `idf build` without --locked) and commit idf.lock.",
                "the dependencies in idf.toml no longer match idf.lock, and --locked forbids updating it"
            );
        }
        p.project.save_lock(lock)?;
        if solved.is_empty() {
            ui::status("Locked", "no dependencies in idf.lock");
        } else {
            ui::status(
                "Locked",
                format!("{} dependencies in idf.lock", solved.len()),
            );
        }
    }
    if let Some(lock) = &p.project.lock
        && !lock.components.is_empty()
    {
        crate::deps::remember(&p.layout, &lock.components)?;
    }
    Ok(())
}

pub fn run_build(ctx: &Ctx, global: &GlobalArgs) -> Result<()> {
    let p = build(ctx, global, "build")?;
    if crate::json::enabled() {
        report_artifacts(&p);
    }
    Ok(())
}

/// `artifact` events for what the build produced, and the result's `data`.
fn report_artifacts(p: &Prepared) {
    let dir = p.layout.dir();
    let read = |name: &str| -> Option<serde_json::Value> {
        serde_json::from_str(&std::fs::read_to_string(dir.join(name)).ok()?).ok()
    };
    let desc = read("project_description.json");
    let field = |k: &str| {
        desc.as_ref()
            .and_then(|d| d[k].as_str())
            .map(|f| dir.join(f))
    };
    let elf = field("app_elf");
    let app = field("app_bin");
    if let Some(flasher) = read("flasher_args.json") {
        for kind in ["bootloader", "partition-table", "app"] {
            if let Some(file) = flasher[kind]["file"].as_str() {
                crate::json::artifact(kind, &dir.join(file));
            }
        }
    }
    if let Some(elf) = &elf {
        crate::json::artifact("elf", elf);
    }
    if let Some(name) = desc.as_ref().and_then(|d| d["project_name"].as_str()) {
        let map = dir.join(format!("{name}.map"));
        if map.is_file() {
            crate::json::artifact("map", &map);
        }
    }
    crate::json::set_data(&serde_json::json!({"build_dir": dir, "elf": elf, "app": app}));
}

/// Remove this target and profile's build directory, or all of `build/`.
pub fn clean(global: &GlobalArgs, all: bool) -> Result<()> {
    let project = Project::require(global.project.as_deref(), "clean")?;
    let target = build::target(&project.manifest, global.target.as_ref());
    let layout = Layout::new(&project.root, &target, global.profile_name());
    let dir = if all {
        layout.build_root()
    } else {
        layout.dir()
    };
    let mut removed = Vec::new();
    if dir.exists() {
        fsx::remove_dir_all(&dir)?;
        let shown = dir.strip_prefix(&project.root).unwrap_or(&dir);
        ui::status("Removed", shown.display().to_string());
        removed.push(dir.clone());
    }
    // A link into a removed build is dangling; drop it.
    let link = project.root.join("compile_commands.json");
    let dangling = std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink())
        && !link.exists();
    if dangling {
        std::fs::remove_file(&link)
            .into_diagnostic()
            .wrap_err_with(|| format!("removing {}", link.display()))?;
        removed.push(link);
    }
    crate::json::set_data(&serde_json::json!({"removed": removed}));
    Ok(())
}

/// `idf.py` on the same generated project and build directory as `idf build`.
pub fn native(ctx: &Ctx, global: &GlobalArgs, args: &[String]) -> Result<()> {
    let p = prepare(ctx, global, "native")?;
    build::generate(&p.project, &p.layout)?;
    let b = p.build();
    let mut cmd = std::process::Command::new(p.installed.python.python());
    b.env().apply(&mut cmd);
    cmd.arg(p.installed.sdk.idf_path().join("tools/idf.py"))
        .arg("-C")
        .arg(p.layout.project_dir())
        .arg("-B")
        .arg(p.layout.dir())
        .args(args);
    ui::detail("Running", format!("{cmd:?}"));
    let status = cmd.status().into_diagnostic().wrap_err("running idf.py")?;
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
    Ok(())
}
