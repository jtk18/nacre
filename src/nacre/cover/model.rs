//! Coverage per file and criterion, keyed the way Devel::Cover keys it:
//! `line -> [location, ...]`, where the nth location on a line is the nth
//! time that line appears in the file's structure list.

use std::collections::{BTreeMap, BTreeSet};

use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone, Default)]
pub struct Statement {
    pub count: u64,
    /// uncoverable class, if marked
    pub uncoverable: Option<String>,
}

/// A branch or condition: one count per outcome.
#[derive(Debug, Clone, Default)]
pub struct Outcomes {
    pub counts: Vec<u64>,
    /// uncoverable class per outcome index (sparse; may be longer than
    /// `counts`, e.g. index 999 for unknown types)
    pub uncoverable: Vec<Option<String>>,
    /// branch: `text`; condition: `left`, `op`, `right`, `type`
    pub text: Option<String>,
    pub left: Option<String>,
    pub op: Option<String>,
    pub right: Option<String>,
    pub type_: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Subroutine {
    pub count: u64,
    pub name: Option<String>,
    pub uncoverable: Option<String>,
}

pub type Lines<T> = BTreeMap<i64, Vec<T>>;

/// Coverage for one source file. A criterion is `Some` once any run had
/// counts for it *and* its structure was found, as in Devel::Cover (where
/// the criterion key exists in the file's hash).
#[derive(Debug, Clone, Default)]
pub struct FileCover {
    pub statement: Option<Lines<Statement>>,
    pub branch: Option<Lines<Outcomes>>,
    pub condition: Option<Lines<Outcomes>>,
    pub subroutine: Option<Lines<Subroutine>>,
    pub pod: Option<Lines<Subroutine>>,
    /// time is a plain total per statement location
    pub time: Option<Lines<u64>>,
}

impl FileCover {
    /// Names of the criteria present, like `keys %$file`.
    pub fn criteria(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.statement.is_some() {
            v.push("statement");
        }
        if self.branch.is_some() {
            v.push("branch");
        }
        if self.condition.is_some() {
            v.push("condition");
        }
        if self.subroutine.is_some() {
            v.push("subroutine");
        }
        if self.pod.is_some() {
            v.push("pod");
        }
        if self.time.is_some() {
            v.push("time");
        }
        v
    }
}

/// Metadata of one run, as reported in `cover.json`.
#[derive(Debug, Clone, Default)]
pub struct RunMeta {
    pub id: String,
    pub start: f64,
    pub fields: BTreeMap<&'static str, Option<Value>>,
}

/// Everything a report needs.
#[derive(Debug, Default)]
pub struct Cover {
    pub files: BTreeMap<String, FileCover>,
    /// union of every run's `collected`
    pub collected: BTreeSet<String>,
    pub runs: Vec<RunMeta>,
    /// how to turn file names into paths
    pub names: Names,
}

/// How a database holds file names, which decides what `cover` opens for
/// a non-ASCII one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Names {
    /// JSON: names come back as character strings, and Perl opens their
    /// UTF-8 encoding. As Devel::Cover stored a name's bytes as characters,
    /// that is not the real file.
    #[default]
    Text,
    /// Sereal and Storable: names are the bytes the file was opened with.
    Bytes,
}

impl Names {
    /// The path of a source file, resolved against `base`.
    pub fn path(self, base: &Path, file: &str) -> PathBuf {
        #[cfg(unix)]
        if self == Names::Bytes {
            use std::os::unix::ffi::OsStringExt;
            let bytes = crate::report::perl_print_bytes(file);
            return base.join(std::ffi::OsString::from_vec(bytes));
        }
        // an absolute path replaces `base`
        base.join(file)
    }
}
