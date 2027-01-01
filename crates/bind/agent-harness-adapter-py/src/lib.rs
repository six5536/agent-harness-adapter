//! The Python extension `agent_harness_adapter._native`: the bindings' glue,
//! which passes strings across the boundary.
//! `agent_harness_adapter/__init__.py` wraps it in an idiomatic Python API.

use agent_harness_adapter_bind::{self as bind, Options, Source};
use pyo3::{exceptions::PyValueError, prelude::*};

fn err(e: String) -> PyErr {
    PyValueError::new_err(e)
}

fn source(path: Option<String>, json: Option<String>) -> PyResult<Source> {
    match (path, json) {
        (Some(p), None) => Ok(Source::Path(p.into())),
        (None, Some(j)) => serde_json_value(&j).map(Source::Json),
        (None, None) => Ok(Source::Config),
        _ => Err(err("give a manifest path or a manifest, not both".into())),
    }
}

fn serde_json_value(text: &str) -> PyResult<bind::Value> {
    bind::value(text).map_err(err)
}

/// Install the manifest's integration, with `options` as JSON, and return
/// the result as JSON.
#[pyfunction]
#[pyo3(signature = (path, json, options))]
fn install(path: Option<String>, json: Option<String>, options: &str) -> PyResult<String> {
    let o = Options::parse(options).map_err(err)?;
    bind::install(source(path, json)?, &o)
        .map(|v| v.to_string())
        .map_err(err)
}

/// Uninstall the manifest's integration, with `options` as JSON, and return
/// the result as JSON.
#[pyfunction]
#[pyo3(signature = (path, json, options))]
fn uninstall(path: Option<String>, json: Option<String>, options: &str) -> PyResult<String> {
    let o = Options::parse(options).map_err(err)?;
    bind::uninstall(source(path, json)?, &o)
        .map(|v| v.to_string())
        .map_err(err)
}

/// Read the status, with `options` as JSON, and return the result as JSON.
#[pyfunction]
#[pyo3(signature = (path, json, options))]
fn status(path: Option<String>, json: Option<String>, options: &str) -> PyResult<String> {
    let o = Options::parse(options).map_err(err)?;
    bind::status(source(path, json)?, &o)
        .map(|v| v.to_string())
        .map_err(err)
}

/// Find the edits, with `options` as JSON, and return each edited file's
/// texts as JSON.
#[pyfunction]
#[pyo3(signature = (path, json, options))]
fn edits(path: Option<String>, json: Option<String>, options: &str) -> PyResult<String> {
    let o = Options::parse(options).map_err(err)?;
    bind::edits(source(path, json)?, &o)
        .map(|v| v.to_string())
        .map_err(err)
}

/// Keep `text` as the project's own beside the tool's block, with `options`
/// as JSON, and return `{report}`, the report of what it kept, as JSON.
#[pyfunction]
#[pyo3(signature = (path, json, text, options))]
fn keep_instructions(
    path: Option<String>,
    json: Option<String>,
    text: &str,
    options: &str,
) -> PyResult<String> {
    let o = Options::parse(options).map_err(err)?;
    bind::keep_instructions(source(path, json)?, text, &o)
        .map(|v| v.to_string())
        .map_err(err)
}

/// Follow the project, with `options` as JSON, and return
/// `{report, exit, kept}` as JSON.
#[pyfunction]
fn follow(tool: &str, options: &str) -> String {
    bind::follow(tool, options).to_string()
}

/// The hook contract's input (Claude Code's), as JSON.
#[pyfunction]
fn parse_hook(harness: &str, event: &str, text: &str) -> PyResult<String> {
    bind::parse_hook(harness, event, text)
        .map(|v| v.to_string())
        .map_err(err)
}

/// The contract's input, and the denial of an input that doesn't parse, as JSON.
#[pyfunction]
fn read_hook(harness: &str, event: &str, text: &str) -> PyResult<String> {
    bind::read_hook(harness, event, text)
        .map(|v| v.to_string())
        .map_err(err)
}

/// What the hook writes for `answer` (Claude Code's answer JSON), as JSON.
#[pyfunction]
fn answer_hook(harness: &str, event: &str, answer: &str) -> PyResult<String> {
    bind::answer_hook(harness, event, answer)
        .map(|v| v.to_string())
        .map_err(err)
}

/// A contract's schema, as JSON.
#[pyfunction]
fn schema(contract: &str) -> PyResult<String> {
    bind::schema(contract).map(|v| v.to_string()).map_err(err)
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(install, m)?)?;
    m.add_function(wrap_pyfunction!(status, m)?)?;
    m.add_function(wrap_pyfunction!(uninstall, m)?)?;
    m.add_function(wrap_pyfunction!(edits, m)?)?;
    m.add_function(wrap_pyfunction!(keep_instructions, m)?)?;
    m.add_function(wrap_pyfunction!(follow, m)?)?;
    m.add_function(wrap_pyfunction!(parse_hook, m)?)?;
    m.add_function(wrap_pyfunction!(read_hook, m)?)?;
    m.add_function(wrap_pyfunction!(answer_hook, m)?)?;
    m.add_function(wrap_pyfunction!(schema, m)?)?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("MANIFEST_VERSION", bind::MANIFEST_VERSION)?;
    Ok(())
}
