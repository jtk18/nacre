//! Per-file structure: `cover_db/structure/<md5 of source>`.
//!
//! A structure file lists, for each criterion, every location Devel::Cover
//! found while compiling the file, in the same order the run files record
//! their counts. Devel::Cover only trusts a structure while the source file
//! on disk still has the digest the structure was made from, so we check
//! that too.

use std::fs;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result};
use md5::{Digest, Md5};
use serde::Deserialize;

use super::counts::PerlInt;
use super::run::check_json_format;

#[derive(Debug, Default, Deserialize)]
pub struct Structure {
    pub file: Option<String>,
    pub digest: Option<String>,
    /// line of each statement
    pub statement: Option<Vec<PerlInt>>,
    /// `[line, {text}]` for each branch
    pub branch: Option<Vec<Located<BranchInfo>>>,
    /// `[line, {left, op, right, type}]` for each condition
    pub condition: Option<Vec<Located<ConditionInfo>>>,
    /// `[line, name]` for each subroutine
    pub subroutine: Option<Vec<Located<Text>>>,
    /// `[line, name]` for each pod-covered sub
    pub pod: Option<Vec<Located<Text>>>,
}

/// A text field as Perl sees it once decoded. Which JSON::MaybeXS backend
/// Devel::Cover writes with changes the JSON: Cpanel::JSON::XS (the one a
/// fresh install picks) writes a scalar that Perl last used as a number as
/// a JSON number, so the condition `$x || 1` is stored with `"right": 1`
/// where JSON::XS writes `"right": "1"`. `cover` reads both as "1".
fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        serde_json::Value::Null => None,
        v => Some(crate::perlfmt::perl_str(&v)),
    })
}

/// A sub's name, read as [`text`] reads text.
#[derive(Debug, Clone, Default)]
pub struct Text(pub Option<String>);

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        text(d).map(Text)
    }
}

/// A `[line, info]` pair. Missing or malformed entries decode as no line,
/// which stops processing at that position, as in Devel::Cover.
#[derive(Debug, Clone)]
pub struct Located<T> {
    pub line: Option<i64>,
    pub info: T,
}

impl<'de, T: Deserialize<'de> + Default> Deserialize<'de> for Located<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw<T> {
            Pair(PerlInt, T),
            Line((PerlInt,)),
            Other(serde::de::IgnoredAny),
        }
        Ok(match Raw::<T>::deserialize(d)? {
            Raw::Pair(l, info) => Located { line: l.0, info },
            Raw::Line((l,)) => Located {
                line: l.0,
                info: T::default(),
            },
            Raw::Other(_) => Located {
                line: None,
                info: T::default(),
            },
        })
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BranchInfo {
    #[serde(default, deserialize_with = "text")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConditionInfo {
    #[serde(default, deserialize_with = "text")]
    pub left: Option<String>,
    #[serde(default, deserialize_with = "text")]
    pub op: Option<String>,
    #[serde(default, deserialize_with = "text")]
    pub right: Option<String>,
    #[serde(rename = "type", default, deserialize_with = "text")]
    pub type_: Option<String>,
}

impl Structure {
    pub fn read(path: &Path) -> Result<Structure> {
        let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        check_json_format(&bytes, path)?;
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
    }

    /// The raw JSON, for merging structures from several databases.
    pub fn read_value(path: &Path) -> Result<serde_json::Value> {
        let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        check_json_format(&bytes, path)?;
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
    }

    /// Lines of the locations of `criterion`, in count order. `time` uses the
    /// statement structure, as in Devel::Cover::DB::Structure.
    pub fn lines(&self, criterion: &str) -> Option<Vec<Option<i64>>> {
        fn ls<T>(v: &Option<Vec<Located<T>>>) -> Option<Vec<Option<i64>>> {
            v.as_ref().map(|v| v.iter().map(|l| l.line).collect())
        }
        match criterion {
            "statement" | "time" => self
                .statement
                .as_ref()
                .map(|v| v.iter().map(|l| l.0).collect()),
            "branch" => ls(&self.branch),
            "condition" => ls(&self.condition),
            "subroutine" => ls(&self.subroutine),
            "pod" => ls(&self.pod),
            _ => None,
        }
    }
}

/// MD5 hex digest of a file's bytes, or None if it can't be read.
pub fn file_digest(path: &Path) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let mut h = Md5::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(format!("{:x}", h.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cpanel::JSON::XS writes numeric-looking text as JSON numbers; that
    /// must not end the list of conditions (as a malformed entry would).
    #[test]
    fn numbers_in_text_fields() {
        let s: Structure = serde_json::from_str(
            r#"{"condition":[[1,{"left":"$x","op":"||","right":1,"type":"or_2"}],
                             [2,{"left":"$y","op":"&&","right":0.5,"type":"and_3"}]],
                "branch":[[5,{"text":10}]],
                "subroutine":[[3,"f"],[4,7]]}"#,
        )
        .unwrap();
        let c = s.condition.unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].line, c[1].line), (Some(1), Some(2)));
        assert_eq!(c[0].info.right.as_deref(), Some("1"));
        assert_eq!(c[1].info.right.as_deref(), Some("0.5"));
        assert_eq!(s.branch.unwrap()[0].info.text.as_deref(), Some("10"));
        let subs = s.subroutine.unwrap();
        assert_eq!(subs[1].line, Some(4));
        assert_eq!(subs[1].info.0.as_deref(), Some("7"));
    }
}
