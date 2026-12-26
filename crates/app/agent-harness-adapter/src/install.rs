//! `agent-harness-adapter install`, `uninstall` and `status`: from a
//! manifest, or from the CONFIG, found or (on the first install) written.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use agent_harness_adapter_core::{
    Force, InstallResult, Item, Scope, Tool, cli, fs,
    manifest::{
        Asked, CONFIG_DIR, CONFIG_NAME, Change, Manifest, ManifestTool, NEW_NAME, Setup,
        repository, standard_sources,
    },
};
use clap::Args;

use crate::{
    error::{Error, Result, say},
    migrate, pick,
};

mod notes;

use notes::Whole;

// sokf:begin args
/// The options every command shares.
#[derive(Debug, Args)]
pub struct Common {
    /// A tool's manifest (TOML, or JSON when it ends in `.json`); without
    /// it, the config `.agents/agent-harness-adapter.toml`, found from the
    /// working directory upwards.
    #[arg(long, value_name = "FILE")]
    pub manifest: Option<PathBuf>,
    /// project, user or local.
    #[arg(long, default_value = "project", value_name = "SCOPE")]
    pub scope: Scope,
    /// The project directory (default: the config's, else the working
    /// directory).
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
    /// Print the result as JSON.
    #[arg(long)]
    pub json: bool,
}

/// `agent-harness-adapter install`.
#[derive(Debug, Args)]
pub struct InstallArgs {
    #[command(flatten)]
    pub common: Common,
    /// The harnesses to add to the config's list, comma-separated or
    /// repeated: ids, or `all`. Every install makes the setup match the list
    /// (default: the list as it is, else the installed ones, else a
    /// question).
    #[arg(long, value_name = "IDS", value_delimiter = ',')]
    pub harness: Vec<String>,
    /// The name a new config gets: its markers and record (default `agents`).
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// Overwrite these parts even if edited by hand (instructions, skills,
    /// hooks, mcp, …, or `all`); repeatable. A part declined in the config
    /// (`[harness.<id>] without = [...]`) is refused. With `--harness`, the
    /// option applies only to those harnesses.
    #[arg(long, value_name = "PART", value_delimiter = ',')]
    pub force: Vec<String>,
    /// Migrate files with changes that git hasn't committed.
    #[arg(long)]
    pub allow_dirty: bool,
    /// Move Claude Code's setup into the standard sources without asking
    /// (also after the config exists).
    #[arg(long)]
    pub migrate: bool,
}

/// `agent-harness-adapter uninstall`.
#[derive(Debug, Args)]
pub struct UninstallArgs {
    #[command(flatten)]
    pub common: Common,
    /// The harnesses from which to remove the setup, comma-separated or
    /// repeated: ids, or `all`, the default. The uninstall also takes each id
    /// off the config's list, but `all` keeps the list.
    #[arg(long, value_name = "IDS", value_delimiter = ',')]
    pub harness: Vec<String>,
    /// Also remove parts edited by hand.
    #[arg(long)]
    pub force: bool,
}

/// `agent-harness-adapter status`.
#[derive(Debug, Args)]
pub struct StatusArgs {
    #[command(flatten)]
    pub common: Common,
    /// The harnesses: ids, or `all` (default: the ones on the config's list
    /// and the installed ones).
    #[arg(long, value_name = "IDS", value_delimiter = ',')]
    pub harness: Vec<String>,
}
// sokf:end args

fn home() -> Result<PathBuf> {
    fs::home_dir().ok_or_else(|| Error::Usage("no home directory: set HOME".into()))
}

/// The setup for `common`: from `--manifest`, else from the config found,
/// else, when `create` gives a name, from a new config of that name, which
/// the install writes, else a refusal.
// sokf-implements: AHA-7_AC-4
// sokf-implements: AHA-7_AC-5
// sokf-implements: AHA-7_AC-6
pub(crate) fn load(common: &Common, create: Option<&str>) -> Result<Setup> {
    let cwd = std::env::current_dir()?;
    let scope = common.scope;
    if let Some(m) = &common.manifest {
        let manifest = Manifest::load(m)?;
        let project = common.root.clone().unwrap_or(cwd);
        return Ok(Setup::new(
            ManifestTool::new(manifest, project, home()?),
            scope,
        ));
    }
    let home = home()?;
    if let Some(setup) = Setup::find(scope, common.root.as_deref(), &cwd, &home)? {
        return Ok(setup);
    }
    // An install at the local scope needs the config of the project scope.
    let needed = match scope {
        Scope::Local => Scope::Project,
        scope => scope,
    };
    let options = same_setup(common, needed);
    let Some(name) = create else {
        return Err(Error::Usage(format!(
            "no config: run agent-harness-adapter install{options}"
        )));
    };
    if scope == Scope::Local {
        return Err(Error::Usage(format!(
            "no config: run agent-harness-adapter install{options} at project scope first"
        )));
    }
    let root = match scope {
        Scope::User => home.clone(),
        _ => common
            .root
            .clone()
            .or_else(|| repository(&cwd, Some(&home)))
            .unwrap_or_else(|| cwd.clone()),
    };
    let path = root.join(CONFIG_DIR).join(format!("{CONFIG_NAME}.toml"));
    if path.exists() {
        return Err(Error::Usage(format!(
            "{} exists but was not found from here: run from its project, or pass --root",
            path.display()
        )));
    }
    let project = if scope == Scope::User { &cwd } else { &root };
    Ok(Setup::create(scope, name, &root, project, &home)?)
}

// sokf-implements: AHA-3_AC-1
// sokf-implements: AHA-8_AC-1
// sokf-implements: AHA-8_AC-2
pub fn run_install(args: &InstallArgs) -> Result<u8> {
    let name = args.name.as_deref().unwrap_or(NEW_NAME);
    let mut setup = load(&args.common, Some(name))?;
    let scope = args.common.scope;
    let mut err = std::io::stderr();
    let asked = if args.harness.is_empty() {
        Asked::Plain
    } else {
        Asked::Named(&args.harness)
    };
    let change = match setup.plan_install(asked)? {
        Some(change) => {
            if asked == Asked::Plain && !change.install.is_empty() {
                say(&mut err, &format!("updating {}", change.install.join(", ")))?;
            }
            change
        }
        None => pick::pick(&setup, pick::interactive(), pick::ask)?,
    };
    // sokf-implements: AHA-8_AC-17
    let is_named = setup.tool().name();
    if let (Some(name), Some(config)) = (&args.name, setup.config())
        && name != is_named
    {
        say(
            &mut err,
            &format!(
                "note: {} keeps its name `{is_named}`: `--name` names a new config only",
                config.path.display()
            ),
        )?;
    }
    // The install's refusals come before the question of the migration. The
    // migration can still create an item's part, so this check leaves out the
    // names of items in `--force`.
    // sokf-implements: KIT-29_AC-5
    // sokf-implements: AHA-8_AC-14
    let force = Force::parts(args.force.iter().cloned());
    let early = match &force {
        Force::Parts(parts) => {
            Force::parts(parts.iter().filter(|p| p.parse::<Item>().is_err()).cloned())
        }
        other => other.clone(),
    };
    setup.check_install(&change, &early)?;
    if let Some(plan) = migration(args, &setup, &mut err)? {
        let root = setup.config().map(|c| c.root.clone()).unwrap_or_default();
        // sokf-implements: AHA-9_AC-10
        setup.check_migration(&change, &force, &plan.writes, &plan.moved, &plan.copied)?;
        // This check comes second, because its error suggests `--allow-dirty`,
        // which wouldn't help with a file in a repository outside the project.
        if scope == Scope::Project && !args.allow_dirty {
            migrate::check_git(&plan, &root)?;
        }
        // The config comes first, because it says which harnesses the
        // project uses, and the migration moves the files that show it.
        let new = setup.is_new();
        setup.write(&change)?;
        say_wrote(new, &setup, &mut err)?;
        if let Some(backup) = migrate::apply(&plan, scope, &root)? {
            say(
                &mut err,
                &format!("backed up the files it changed to {}", backup.display()),
            )?;
        }
        // The install recreates some files that the migration deleted.
        setup.set_file_permissions(plan.permissions);
        say(
            &mut err,
            "migrated Claude Code's setup; edit AGENTS.md and .agents/ from now on",
        )?;
        setup.reload()?;
    }
    let new = setup.is_new();
    let result = setup.install(&change, &force);
    say_wrote(new, &setup, &mut err)?;
    print(&args.common, &result?, &setup, &change, false, &mut err)
}

/// Says that the run wrote the config, when it was `new` and isn't any more.
fn say_wrote(new: bool, setup: &Setup, err: &mut impl Write) -> Result<()> {
    if let Some(config) = setup.config().filter(|_| new && !setup.is_new()) {
        say(err, &format!("wrote {}", config.path.display()))?;
    }
    Ok(())
}

/// The migration to do before the install: the one requested with
/// `--migrate`, or the one that the user accepts while the record has no
/// harness.
// sokf-implements: AHA-9_AC-1
fn migration(
    args: &InstallArgs,
    setup: &Setup,
    err: &mut impl Write,
) -> Result<Option<migrate::Plan>> {
    let Some(config) = setup.config() else {
        return Ok(None);
    };
    let scope = setup.scope();
    if scope == Scope::Local || (!args.migrate && setup.is_installed()?) {
        return Ok(None);
    }
    let plan = match migrate::plan(scope, &config.root, &same_setup(&args.common, scope)) {
        Ok(plan) => plan,
        // sokf-implements: AHA-9_AC-4
        // Without `--migrate`, the command only offers the migration, so a
        // conflict doesn't stop the install.
        Err(e) if !args.migrate => {
            say(err, &format!("note: {e}"))?;
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    // No harness gets the files moved to a place that the config doesn't
    // read, so only `--migrate` moves them there.
    if !args.migrate && !reads(setup, &plan) {
        return Ok(None);
    }
    // With `--migrate`, the user asked for the move, so the command says why
    // nothing moves.
    // sokf-implements: AHA-9_AC-9
    if plan.is_empty() && args.migrate && !plan.left.is_empty() {
        write!(err, "{}", plan.describe(&config.root))?;
    }
    let wanted = !plan.is_empty() && wants_migration(args, &plan, &config.root, err)?;
    Ok(wanted.then_some(plan))
}

/// Whether the config reads each place into which `plan` moves something.
fn reads(setup: &Setup, plan: &migrate::Plan) -> bool {
    let integration = setup.tool().manifest().integration(setup.scope());
    let sources: Vec<&Path> = standard_sources(setup.scope())
        .iter()
        .filter_map(|(item, _)| integration.source(*item))
        .chain(integration.missing())
        .map(|s| s.path.as_path())
        .collect();
    plan.moves.iter().all(|m| {
        let to = std::path::absolute(&m.to).unwrap_or_else(|_| m.to.clone());
        sources.iter().any(|s| to.starts_with(s))
    })
}

/// The options that make another command act on the setup of `common` at
/// `scope`, each after a space, for a command in a message.
// sokf-implements: AHA-3_AC-8
fn same_setup(common: &Common, scope: Scope) -> String {
    let mut out = Vec::new();
    for (option, path) in [("manifest", &common.manifest), ("root", &common.root)] {
        let Some(path) = path else { continue };
        let path = path.display().to_string();
        let quote = if path.contains(char::is_whitespace) {
            "\""
        } else {
            ""
        };
        out.push(format!(" --{option} {quote}{path}{quote}"));
    }
    if scope != Scope::Project {
        out.push(format!(" --scope {scope}"));
    }
    out.concat()
}

/// Whether to migrate: `--migrate`, else the user's answer when there is a
/// terminal, else no, with a note naming `--migrate`.
// sokf-implements: AHA-9_AC-1
fn wants_migration(
    args: &InstallArgs,
    plan: &migrate::Plan,
    root: &Path,
    err: &mut impl Write,
) -> Result<bool> {
    write!(err, "{}", plan.describe(root))?;
    if args.migrate {
        return Ok(true);
    }
    if !pick::interactive() {
        say(
            err,
            &format!(
                "note: not migrated; `agent-harness-adapter install{} --migrate` moves it",
                same_setup(&args.common, args.common.scope)
            ),
        )?;
        return Ok(false);
    }
    dialoguer::Confirm::new()
        .with_prompt("Migrate your current Claude Code settings to agent-harness-adapter?")
        .default(true)
        .interact_on(&dialoguer::console::Term::stderr())
        .map_err(|e| Error::Usage(format!("could not ask: {e}")))
}

// sokf-implements: AHA-3_AC-5
pub fn run_uninstall(args: &UninstallArgs) -> Result<u8> {
    let mut setup = load(&args.common, None)?;
    let change = setup.plan_uninstall(&args.harness)?;
    let has_no_record = notes::has_no_record(&setup, &args.harness)?;
    let result = setup.uninstall(&change, args.force)?;
    let mut err = std::io::stderr();
    let code = print(&args.common, &result, &setup, &change, args.force, &mut err)?;
    if has_no_record && !args.common.json {
        let run = Whole::Uninstall { forced: args.force };
        notes::no_record(&args.common, &setup, run, &mut err)?;
    }
    Ok(code)
}

// sokf-implements: AHA-3_AC-2
pub fn run_status(args: &StatusArgs) -> Result<u8> {
    let setup = load(&args.common, None)?;
    let result = setup.status(&args.harness)?;
    let mut err = std::io::stderr();
    print(
        &args.common,
        &result,
        &setup,
        &Change::default(),
        false,
        &mut err,
    )?;
    if !args.common.json && notes::has_no_record(&setup, &args.harness)? {
        notes::no_record(&args.common, &setup, Whole::Status, &mut err)?;
    }
    Ok(if result.in_sync() {
        cli::EXIT_OK
    } else {
        cli::EXIT_ERRORS
    })
}

/// Prints the result on stdout as text or JSON. With text, also writes to
/// `stderr` the notes of [`notes::edited`]. From the config, the text leaves out
/// the standard sources that the user doesn't use.
// sokf-implements: AHA-3_AC-3
fn print(
    common: &Common,
    result: &InstallResult,
    setup: &Setup,
    change: &Change,
    forced: bool,
    stderr: &mut impl Write,
) -> Result<u8> {
    if common.json {
        let line = cli::json_line(result)
            .map_err(|e| agent_harness_adapter_core::Error::Internal(e.to_string()))?;
        cli::write_stdout(&line)?;
        return Ok(cli::EXIT_OK);
    }
    // sokf-implements: AHA-3_AC-6
    let mut shown = result.clone();
    if setup.config().is_some() {
        let unused = standard_sources(common.scope);
        shown
            .missing
            .retain(|m| !unused.iter().any(|(i, p)| *i == m.item && *p == m.path));
    }
    cli::write_stdout(shown.to_text().as_bytes())?;
    notes::edited(common, result, setup, change, forced, stderr)?;
    Ok(cli::EXIT_OK)
}
