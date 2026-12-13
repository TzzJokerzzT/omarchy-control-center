//! Omarchy Control Center — inventory and controlled lifecycle operations for
//! software installed on Omarchy / Arch Linux.

mod adapters;
mod app;
mod application;
mod cli;
mod domain;
mod infrastructure;
mod term;
mod ui;

use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Context;

use crate::application::{AdapterRegistry, operations};
use crate::cli::Args;
use crate::infrastructure::config::Config;
use crate::infrastructure::history::History;
use crate::infrastructure::paths::AppPaths;
use crate::infrastructure::process::SystemRunner;
use crate::infrastructure::reclaim::FileReclaimer;
use crate::infrastructure::system::{SystemInfo, guard_not_root};

fn main() -> ExitCode {
    let args = Args::parse_args();
    match run(args) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(1)
        }
    }
}

fn run(args: Args) -> anyhow::Result<ExitCode> {
    let paths =
        AppPaths::resolve(args.config.clone()).context("cannot resolve the user directories")?;
    paths.ensure().map_err(|error| anyhow::anyhow!("{error}"))?;
    infrastructure::logging::init(&paths.log_file, args.log_level.as_deref())
        .context("cannot open the diagnostic log")?;

    let system = SystemInfo::detect();
    tracing::info!(
        system = %system.display_name(),
        arch_like = system.is_arch_like,
        omarchy = system.is_omarchy,
        euid = ?system.euid,
        read_only_requested = args.read_only,
        "starting"
    );

    // The interface itself must never run privileged.
    if let Err(refusal) = guard_not_root(system.euid) {
        tracing::error!("{refusal}");
        eprintln!("{refusal}");
        return Ok(ExitCode::from(2));
    }

    let mut notices = Vec::new();
    let config = match Config::load(&paths.config_file) {
        Ok(config) => config,
        Err(error) => {
            tracing::warn!(%error, "configuration");
            notices.push(format!("{error} — using defaults"));
            Config::default()
        }
    };
    if !system.is_arch_like {
        notices.push(format!(
            "{} is not Arch-based: pacman is expected to be missing and most adapters will report unavailable",
            system.display_name()
        ));
    }

    let read_only = args.read_only || config.read_only;

    // Order matters and is documented: --extra-search-path first, then the
    // configured paths, then the inherited PATH.
    let mut search_paths: Vec<std::path::PathBuf> = Vec::new();
    if let Some(dir) = &args.extra_search_path {
        search_paths.push(dir.clone());
    }
    search_paths.extend(config.extra_search_paths.iter().cloned());
    let runner: Arc<dyn infrastructure::process::CommandRunner> = if search_paths.is_empty() {
        Arc::new(SystemRunner::new())
    } else {
        for extra in &search_paths {
            tracing::info!(path = %extra.display(), "prepended search path");
        }
        Arc::new(SystemRunner::with_extra_paths(search_paths))
    };
    // Themes: built-ins plus whatever the user dropped in their theme directory.
    let themes = ui::theme::catalogue(&paths.config_dir);
    let preferences_path = paths.state_dir.join("preferences.toml");
    let preferences = infrastructure::preferences::Preferences::load(&preferences_path);
    let theme_dir = ui::theme::user_theme_dir(&paths.config_dir);

    // The configuration wins over the choice made in the selector: if someone pinned a
    // theme in config.toml, opening the selector must not silently override it.
    let wanted = config.theme.clone().or_else(|| preferences.theme.clone());
    let theme = match &wanted {
        Some(id) => match themes.find(id) {
            Some(theme) => theme.clone(),
            None => {
                let message = format!(
                    "theme '{id}' was requested but no theme with that id exists; using the default"
                );
                tracing::warn!("{message}");
                notices.push(message);
                themes
                    .find("default")
                    .cloned()
                    .unwrap_or_else(ui::theme::default_theme)
            }
        },
        None => themes
            .find("default")
            .cloned()
            .unwrap_or_else(ui::theme::default_theme),
    };
    for problem in &themes.problems {
        tracing::warn!(%problem, "theme file rejected");
        notices.push(format!("theme file rejected: {problem}"));
    }

    let reclaimer: Arc<dyn infrastructure::reclaim::Reclaimer> =
        Arc::new(FileReclaimer::new(paths.state_dir.clone()));
    let registry = adapters::build_registry(Arc::clone(&runner), Arc::clone(&reclaimer))
        .context("cannot build the adapter registry")?;

    if args.check_update {
        return report_update_check(runner.as_ref(), &paths).map(|()| ExitCode::SUCCESS);
    }
    if args.update {
        return apply_update(runner.as_ref(), &paths).map(|()| ExitCode::SUCCESS);
    }

    if args.print_inventory {
        return print_inventory(&registry, args.adapter.as_deref()).map(|()| ExitCode::SUCCESS);
    }
    if args.print_updates {
        return print_updates(&registry, args.adapter.as_deref()).map(|()| ExitCode::SUCCESS);
    }
    if let Some(target) = &args.print_plan {
        return print_plan(
            &registry,
            target,
            args.adapter.as_deref(),
            args.kind.into(),
            read_only,
        )
        .map(|()| ExitCode::SUCCESS);
    }

    app::run(app::Bootstrap {
        registry: Arc::new(registry),
        reclaimer,
        runner: Arc::clone(&runner),
        state_dir: paths.state_dir.clone(),
        check_for_updates: config.check_for_updates,
        theme,
        themes,
        theme_dir,
        preferences_path,
        history: History::new(paths.history_file.clone()),
        system,
        read_only,
        notices,
    })
    .context("interface failure")?;

    Ok(ExitCode::SUCCESS)
}

fn current_version() -> Option<infrastructure::update::Version> {
    infrastructure::update::Version::parse(env!("CARGO_PKG_VERSION"))
}

/// `--check-update`: one line about the newest release. Touches the network, nothing else.
fn report_update_check(
    runner: &dyn infrastructure::process::CommandRunner,
    paths: &AppPaths,
) -> anyhow::Result<()> {
    let current = current_version()
        .ok_or_else(|| anyhow::anyhow!("this build has an unparseable version"))?;
    let updater = infrastructure::update::Updater::new(runner, paths.state_dir.join("update"));
    match updater.check(&current) {
        Ok(outcome) => {
            println!("{}", outcome.summary());
            if let infrastructure::update::CheckOutcome::Newer { .. } = outcome {
                println!("install it with: {} --update --yes", env!("CARGO_PKG_NAME"));
            }
            Ok(())
        }
        Err(error) => Err(anyhow::anyhow!("{error}")),
    }
}

/// `--update --yes`: download, verify the published checksum, then swap the binary.
fn apply_update(
    runner: &dyn infrastructure::process::CommandRunner,
    paths: &AppPaths,
) -> anyhow::Result<()> {
    let current = current_version()
        .ok_or_else(|| anyhow::anyhow!("this build has an unparseable version"))?;
    let executable = std::env::current_exe().context("cannot locate this executable")?;
    let executable = executable.canonicalize().unwrap_or(executable);

    println!("running v{current}; looking for a newer release…");
    let updater = infrastructure::update::Updater::new(runner, paths.state_dir.join("update"));
    match updater.install(&current, &executable) {
        Ok(latest) if latest == current => {
            println!("v{current} is already the newest release; nothing to do");
            Ok(())
        }
        Ok(latest) => {
            println!("installed v{latest}; it takes effect the next time you start the program");
            Ok(())
        }
        Err(error) => Err(anyhow::anyhow!("{error}")),
    }
}

/// Prints exactly the plan a destructive operation would run, and exits without
/// executing anything. The interface shows this same value.
fn print_plan(
    registry: &AdapterRegistry,
    target: &str,
    only_adapter: Option<&str>,
    kind: crate::domain::OperationKind,
    read_only: bool,
) -> anyhow::Result<()> {
    // Refuse before reading anything: a read-only session must not even look for a
    // component to plan against, and the answer must not depend on what is installed.
    if read_only {
        return Err(anyhow::anyhow!("{}", operations::PrepareError::ReadOnly));
    }

    #[derive(serde::Serialize)]
    struct PlanExport<'a> {
        fingerprint: &'a str,
        executable: bool,
        plan: &'a crate::domain::OperationPlan,
    }

    let snapshot = registry.load_all();
    let component = snapshot
        .components
        .iter()
        .find(|component| component.id.native_id == target)
        .filter(|component| only_adapter.is_none_or(|wanted| component.id.adapter == wanted))
        .ok_or_else(|| anyhow::anyhow!("{target} is not installed according to any adapter"))?;

    match operations::prepare(registry, component, kind, read_only) {
        Ok(pending) => {
            let export = PlanExport {
                fingerprint: pending.fingerprint(),
                executable: pending.plan.is_executable(),
                plan: &pending.plan,
            };
            let stdout = std::io::stdout();
            let mut handle = stdout.lock();
            serde_json::to_writer_pretty(&mut handle, &export)
                .context("cannot serialize the plan")?;
            handle.write_all(b"\n")?;
            Ok(())
        }
        Err(error) => Err(anyhow::anyhow!("{error}")),
    }
}

/// Headless pending-updates export. It answers with what each integration could see *and*
/// what it could not, so an empty report list is never read as "up to date". `only_adapter`
/// restricts the answer the way `--print-inventory` does: an export that claims a scope must
/// not query, count or report outside it.
fn print_updates(registry: &AdapterRegistry, only_adapter: Option<&str>) -> anyhow::Result<()> {
    #[derive(serde::Serialize)]
    struct Export<'a> {
        pending: usize,
        up_to_date: bool,
        reports: Vec<&'a crate::domain::UpdateReport>,
        failures: Vec<&'a crate::application::AdapterFailure>,
    }

    let snapshot = match only_adapter {
        Some(adapter) => registry.available_updates_for(adapter).ok_or_else(|| {
            anyhow::anyhow!("no integration with the id '{adapter}' is registered")
        })?,
        None => registry.available_updates(),
    };
    let export = Export {
        pending: snapshot.pending(),
        up_to_date: snapshot.is_up_to_date(),
        reports: snapshot.reports.iter().collect(),
        failures: snapshot.failures.iter().collect(),
    };

    let stdout = std::io::stdout();
    let mut handle = stdout.lock();
    serde_json::to_writer_pretty(&mut handle, &export)
        .context("cannot serialize the pending updates")?;
    handle.write_all(b"\n")?;
    Ok(())
}

/// Headless inventory export. Never touches the terminal and never mutates
/// anything: it only lists what the adapters report.
fn print_inventory(registry: &AdapterRegistry, only_adapter: Option<&str>) -> anyhow::Result<()> {
    #[derive(serde::Serialize)]
    struct Export<'a> {
        adapters: Vec<&'a crate::domain::AdapterStatus>,
        components: Vec<&'a crate::domain::Component>,
        failures: Vec<&'a crate::application::AdapterFailure>,
        duplicates: Vec<&'a crate::application::DuplicateIdentity>,
    }

    let snapshot = registry.load_all();
    let export = Export {
        adapters: snapshot
            .statuses
            .iter()
            .filter(|status| only_adapter.is_none_or(|wanted| status.id == wanted))
            .collect(),
        components: snapshot
            .components
            .iter()
            .filter(|component| only_adapter.is_none_or(|wanted| component.id.adapter == wanted))
            .collect(),
        failures: snapshot.failures.iter().collect(),
        duplicates: snapshot.duplicates.iter().collect(),
    };

    let stdout = std::io::stdout();
    let mut handle = stdout.lock();
    serde_json::to_writer_pretty(&mut handle, &export).context("cannot serialize the inventory")?;
    handle.write_all(b"\n")?;
    Ok(())
}
