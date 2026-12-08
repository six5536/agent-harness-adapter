//! Findings and the report: the severities error, warning, and info, the
//! text form, with one `<path>:<line>: <level>: <message> (<authority>)`
//! line for each finding and the counts line, and the JSON form.

mod collect;
mod finding;

pub use collect::Report;
pub use finding::{Finding, Severity};
