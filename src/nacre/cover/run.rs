//! The `cover.14` database file: `{ "runs": { "<run id>": Run, ... } }`.
//!
//! Each test process writes one of these to `cover_db/runs/<id>/cover.14`;
//! `cover` merges them all into `cover_db/cover.14`. Both have the same shape.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::Value;

use super::counts::{perl_numify, CritCounts};
use super::format;
use super::model::Names;

/// Name of the database file inside a db or run directory (`$DB` in
/// Devel::Cover::DB).
pub const DB_FILE: &str = "cover.14";

#[derive(Debug, Default, Deserialize)]
pub struct DbFile {
    /// How the format it was read from holds file names.
    #[serde(skip)]
    pub names: Names,
    /// A run may be `null` (Devel::Cover's self-cover mode); those are dropped.
    #[serde(default)]
    pub runs: HashMap<String, Option<Run>>,
}

/// One test process's coverage. Only the fields nacre needs are decoded; the
/// bulky `vec` bit-vectors are skipped.
#[derive(Debug, Default, Deserialize)]
pub struct Run {
    /// Criteria collected. Runs without it are ignored when computing
    /// coverage (but still take part in merging).
    pub collected: Option<Vec<String>>,
    /// file -> criterion -> counts
    #[serde(default)]
    pub count: HashMap<String, HashMap<String, CritCounts>>,
    /// file -> MD5 of the file's contents when it was run
    #[serde(default)]
    pub digests: HashMap<String, Option<String>>,

    // Metadata, kept as raw JSON values and passed through to reports.
    pub run: Option<Value>,
    pub perl: Option<Value>,
    #[serde(rename = "OS")]
    pub os: Option<Value>,
    pub dir: Option<Value>,
    pub name: Option<Value>,
    pub version: Option<Value>,
    #[serde(rename = "abstract")]
    pub abstract_: Option<Value>,
    pub start: Option<Value>,
    pub finish: Option<Value>,
}

impl Run {
    /// `$run->{start} || 0`, numified the way Perl would.
    pub fn start_num(&self) -> f64 {
        self.start.as_ref().map(value_num).unwrap_or(0.0)
    }

    /// The truthy digest recorded for `file`, if any.
    pub fn digest(&self, file: &str) -> Option<&str> {
        self.digests
            .get(file)
            .and_then(|d| d.as_deref())
            .filter(|d| perl_truthy(d))
    }
}

/// Perl's numeric value of a JSON scalar.
pub fn value_num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => perl_numify(s),
        Value::Bool(b) => *b as u8 as f64,
        _ => 0.0,
    }
}

/// Perl truthiness of a string: false for "" and "0".
pub fn perl_truthy(s: &str) -> bool {
    !(s.is_empty() || s == "0")
}

/// Read a `cover.14` file, in any format Devel::Cover writes.
pub fn read_db_file(path: &Path) -> Result<DbFile> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let mut db: DbFile = format::parse(&bytes, path)?;
    if format::detect(&bytes) != Some(format::Format::Json) {
        db.names = Names::Bytes;
    }
    Ok(db)
}
