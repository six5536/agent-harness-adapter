//! A tool's integration declared in a manifest (`AHA-1`), for a tool not
//! written in Rust. The command `agent-harness-adapter` and the bindings
//! load the manifest, and [`ManifestTool`] makes it a [`Tool`].

mod build;
mod config;
mod file;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub use config::{
    CONFIG_DIR, CONFIG_NAME, Found, config_text, find_config, project_dirs, standard_sources,
};
use file::{Harnesses, ManifestFile, ScopeFile, VersionOnly};
use serde_json::Value;

use crate::{
    Error, Result,
    fs::read_text,
    harness::{self, DeclinedStore, Harness, Scope, TomlDeclined, Tool},
    integration::Integration,
};

/// The version of the manifest format read by the library.
pub const VERSION: u64 = 1;

const SCOPES: [Scope; 3] = [Scope::Project, Scope::User, Scope::Local];

/// The integration and the paths of one scope.
#[derive(Debug, Clone)]
struct ScopeData {
    integration: Integration,
    record: String,
    declined: String,
}

// sokf:begin manifest
/// A loaded manifest: the tool's name, its harnesses, and, for each scope,
/// its integration and the paths of its record and of its declined parts.
/// Loading the manifest reads the file of each of its text values.
#[derive(Debug, Clone)]
pub struct Manifest {
    name: String,
    harnesses: Vec<String>,
    scopes: Vec<ScopeData>,
}
// sokf:end manifest

impl Manifest {
    /// The manifest at `path`: TOML, or JSON when the file's extension is
    /// `.json`.
    // sokf-implements: AHA-1_AC-1
    pub fn load(path: &Path) -> Result<Manifest> {
        Self::load_in(path, path.parent().unwrap_or(Path::new(".")))
    }

    /// The manifest at `path`, with its paths resolved against `dir` instead
    /// of its own directory, as for the config, whose paths resolve against
    /// the project's root (`AHA-1_AC-12`).
    // sokf-implements: AHA-1_AC-12
    pub fn load_in(path: &Path, dir: &Path) -> Result<Manifest> {
        let display = path.display().to_string();
        let text = read_text(path)?.ok_or_else(|| Error::file(&display, "no such file"))?;
        let json = path.extension().is_some_and(|e| e == "json");
        Self::from_text(&text, json, dir, &display)
    }

    /// The manifest in `text`, such as a config not yet written: JSON when
    /// `json` is true, else TOML. Its paths resolve against `dir`, and
    /// errors give it as `display`.
    pub fn from_text(text: &str, json: bool, dir: &Path, display: &str) -> Result<Manifest> {
        let display = display.to_string();
        let manifest = if json {
            parse(&display, serde_json::from_str(text), || {
                serde_json::from_str(text)
            })?
        } else {
            parse(&display, toml_edit::de::from_str(text), || {
                toml_edit::de::from_str(text)
            })?
        };
        Self::build(manifest, dir, &display)
    }

    /// The manifest in `value`, such as one given by a binding. Its paths
    /// resolve against `dir`, and errors give it as `display`.
    pub fn from_json(value: Value, dir: &Path, display: &str) -> Result<Manifest> {
        let manifest = parse(display, serde_json::from_value(value.clone()), || {
            serde_json::from_value(value)
        })?;
        Self::build(manifest, dir, display)
    }

    // sokf-implements: AHA-1_AC-3
    // sokf-implements: AHA-1_AC-6
    fn build(m: ManifestFile, dir: &Path, display: &str) -> Result<Manifest> {
        let err = |message: String| Error::file(display, message);
        if !crate::harness::is_tool_name(&m.name) {
            return Err(err(format!(
                "`name`: `{}` is not letters, digits, `-`, `_` and `.`, nor dots alone",
                m.name
            )));
        }
        let builtin: Vec<String> = harness::builtin()
            .iter()
            .map(|h| h.id().to_string())
            .collect();
        let harnesses = match &m.harnesses {
            None => builtin.clone(),
            Some(Harnesses::All(all)) if all == "all" => builtin.clone(),
            Some(Harnesses::All(other)) => {
                return Err(err(format!(
                    "`harnesses`: `{other}` is not `all` or a list"
                )));
            }
            Some(Harnesses::List(ids)) => {
                if let Some(bad) = ids.iter().find(|id| !builtin.contains(id)) {
                    return Err(err(format!("`harnesses`: no harness `{bad}`")));
                }
                ids.clone()
            }
        };
        let adapter = m.adapter.as_deref().unwrap_or("agent-harness-adapter");
        let cx = build::Ctx {
            dir,
            display,
            name: &m.name,
            adapter,
            harnesses: &harnesses,
        };
        let scopes = m.scopes.clone().unwrap_or_default();
        let mut out = Vec::new();
        for scope in SCOPES {
            let table = match scope {
                Scope::User => scopes.user.as_ref(),
                Scope::Local => scopes.local.as_ref(),
                _ => scopes.project.as_ref(),
            };
            let empty = ScopeFile::default();
            let table = table.unwrap_or(&empty);
            let items = m.items().with(table.items());
            let integration =
                cx.integration(items)
                    .map_err(|e| match (e, table_name(scope, table)) {
                        (Error::File { file, message }, Some(t)) => Error::File {
                            file,
                            message: format!("{message} (at {t} scope)"),
                        },
                        (e, _) => e,
                    })?;
            let record = record_path(&m.name, m.record.as_deref(), table.record.as_deref(), scope);
            let declined = table
                .declined
                .clone()
                .or_else(|| m.declined.clone())
                .unwrap_or_else(|| format!(".{}/config.toml", m.name));
            out.push(ScopeData {
                integration,
                record,
                declined,
            });
        }
        Ok(Manifest {
            name: m.name,
            harnesses,
            scopes: out,
        })
    }

    /// The tool's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The tool's harness ids, in the tool's order of preference.
    pub fn harness_ids(&self) -> &[String] {
        &self.harnesses
    }

    /// The integration at `scope`.
    pub fn integration(&self, scope: Scope) -> &Integration {
        &self.scope(scope).integration
    }

    fn scope(&self, scope: Scope) -> &ScopeData {
        let n = SCOPES.iter().position(|s| *s == scope).expect("a scope");
        &self.scopes[n]
    }

    /// The JSON Schema of a manifest file.
    #[cfg(feature = "schemars")]
    pub fn schema() -> Value {
        serde_json::to_value(schemars::schema_for!(ManifestFile)).expect("a schema serialises")
    }
}

/// The path of the record at `scope`, relative to the scope's root, for the
/// manifest named `name`, whose top level gives `record` and whose table
/// for `scope` gives `scoped` (`AHA-1_AC-3`, `AHA-1_AC-6`). The path is the
/// scope table's, else the top level's, except at the local scope, else
/// `.<name>/harness.toml`, or `.<name>/harness.local.toml` at the local
/// scope.
pub(crate) fn record_path(
    name: &str,
    record: Option<&str>,
    scoped: Option<&str>,
    scope: Scope,
) -> String {
    if let Some(r) = scoped {
        return r.to_string();
    }
    match (scope, record) {
        (Scope::Local, _) => format!(".{name}/harness.local.toml"),
        (_, Some(r)) => r.to_string(),
        _ => format!(".{name}/harness.toml"),
    }
}

/// The name of the table for `scope`, for an error message, when the table
/// sets any item.
fn table_name(scope: Scope, table: &ScopeFile) -> Option<&'static str> {
    let items = table.items();
    let own = items.instructions.is_some()
        || items.hook_match.is_some()
        || items.block_order.is_some()
        || items.skills.is_some()
        || items.hooks.is_some()
        || items.mcp_servers.is_some()
        || items.allow_commands.is_some()
        || items.allow_mcp_tools.is_some()
        || items.deny_commands.is_some()
        || items.agents.is_some()
        || items.commands.is_some()
        || items.parts.is_some();
    own.then(|| scope.as_str())
}

/// The manifest file, from its version alone, `version`, and then from the
/// whole file, `full`. The version comes first, so that a manifest of
/// another version is refused for its version.
// sokf-implements: AHA-1_AC-2
// sokf-implements: AHA-1_AC-7
fn parse<E: std::fmt::Display>(
    display: &str,
    version: std::result::Result<VersionOnly, E>,
    full: impl FnOnce() -> std::result::Result<ManifestFile, E>,
) -> Result<ManifestFile> {
    let refuse = |v: u64| {
        Error::file(
            display,
            format!("version {v} is not one agent-harness-adapter reads ({VERSION})"),
        )
    };
    match version {
        Ok(v) if v.version != VERSION => return Err(refuse(v.version)),
        _ => {}
    }
    let m = full().map_err(|e| Error::file(display, e.to_string().trim_end().to_string()))?;
    if m.version != VERSION {
        return Err(refuse(m.version));
    }
    Ok(m)
}

// sokf:begin manifest-tool
/// A [`Manifest`] as a [`Tool`], whose project and local scopes are under
/// `project`, and whose user scope is under `home`.
// sokf-implements: AHA-1_AC-9
#[derive(Debug, Clone)]
pub struct ManifestTool {
    manifest: Manifest,
    project: PathBuf,
    home: PathBuf,
}
// sokf:end manifest-tool

impl ManifestTool {
    /// The tool of `manifest`, for the project directory `project` and the
    /// home directory `home`.
    pub fn new(manifest: Manifest, project: impl Into<PathBuf>, home: impl Into<PathBuf>) -> Self {
        ManifestTool {
            manifest,
            project: project.into(),
            home: home.into(),
        }
    }

    /// The manifest.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
}

impl Tool for ManifestTool {
    fn name(&self) -> &str {
        &self.manifest.name
    }

    fn harnesses(&self) -> Vec<Arc<dyn Harness>> {
        self.manifest
            .harnesses
            .iter()
            .filter_map(|id| harness::find(id))
            .collect()
    }

    fn integration(&self, scope: Scope) -> Integration {
        self.manifest.integration(scope).clone()
    }

    fn root(&self, scope: Scope) -> Result<PathBuf> {
        Ok(match scope {
            Scope::User => self.home.clone(),
            _ => self.project.clone(),
        })
    }

    fn record_path(&self, scope: Scope) -> Result<PathBuf> {
        Ok(self.root(scope)?.join(&self.manifest.scope(scope).record))
    }

    fn declined_store(&self, scope: Scope) -> Result<Box<dyn DeclinedStore + '_>> {
        let path = &self.manifest.scope(scope).declined;
        let display = match scope {
            Scope::User => format!("~/{path}"),
            _ => path.clone(),
        };
        Ok(Box::new(TomlDeclined::new(
            self.root(scope)?.join(path),
            display,
        )))
    }
}

#[cfg(test)]
mod tests;
