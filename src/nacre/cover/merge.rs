//! `nacre merge`: fold `cover_db/runs/*` into `cover_db/cover.14`, as
//! `Devel::Cover::DB::merge_runs` does, so `cover` (or nacre) can read the
//! merged database later.
//!
//! Runs are kept as generic JSON so fields nacre doesn't otherwise need
//! (`vec`, anything a future Devel::Cover adds) survive unchanged. The
//! structure files are left alone: Devel::Cover re-validates them against
//! the sources on every read anyway.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde_json::{Map, Value};

use super::db::run_files;
use super::format::{detect, Format};
use super::run::{perl_truthy, DB_FILE};

#[derive(Debug, Default)]
pub struct MergeStats {
    pub runs_merged: usize,
    pub run_dirs_removed: usize,
    pub changed_files: Vec<String>,
}

fn read_runs(path: &Path) -> Result<Map<String, Value>> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    // Merging writes JSON, and `cover` reads every file of a database in the
    // one format it is set to use.
    if !matches!(detect(&bytes), Some(Format::Json)) {
        bail!(
            "{} is not JSON; nacre can report on Sereal and Storable databases but only merges JSON ones",
            path.display()
        );
    }
    let mut v: Value =
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    Ok(match v.get_mut("runs").map(Value::take) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    })
}

fn truthy_digest(run: &Value, file: &str) -> Option<String> {
    run.get("digests")?
        .get(file)?
        .as_str()
        .filter(|d| perl_truthy(d))
        .map(str::to_string)
}

fn remove_file(run: &mut Value, file: &str) {
    for k in ["digests", "count", "vec"] {
        if let Some(Value::Object(m)) = run.get_mut(k) {
            m.remove(file);
        }
    }
}

/// Merge every run directory into `db/cover.14` and delete the merged
/// directories. With `dry_run`, only report what would happen.
pub fn merge_runs(db: &Path, dry_run: bool) -> Result<MergeStats> {
    let mut stats = MergeStats::default();
    let main = db.join(DB_FILE);
    let mut runs: Map<String, Value> = if main.exists() {
        read_runs(&main)?
    } else {
        Map::new()
    };

    // file -> ids of merged runs holding a truthy digest for it
    let mut holders: HashMap<String, Vec<String>> = HashMap::new();
    for (id, run) in &runs {
        if let Some(Value::Object(d)) = run.get("digests") {
            for f in d.keys() {
                if truthy_digest(run, f).is_some() {
                    holders.entry(f.clone()).or_default().push(id.clone());
                }
            }
        }
    }

    let files = run_files(db)?;
    let parsed: Vec<Result<Map<String, Value>>> = files.par_iter().map(|p| read_runs(p)).collect();
    for new in parsed {
        let new = new?;
        let mut new: Vec<(String, Value)> = new.into_iter().collect();
        new.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, run) in new {
            if run.is_null() {
                runs.insert(id, run);
                continue;
            }
            // A newer digest for a file drops what older runs recorded.
            if let Some(Value::Object(d)) = run.get("digests") {
                for f in d.keys() {
                    let Some(digest) = truthy_digest(&run, f) else {
                        continue;
                    };
                    if let Some(ids) = holders.get_mut(f) {
                        ids.retain(|old| {
                            let Some(r) = runs.get_mut(old) else {
                                return false;
                            };
                            match truthy_digest(r, f) {
                                Some(od) if od != digest => {
                                    remove_file(r, f);
                                    stats.changed_files.push(f.clone());
                                    false
                                }
                                Some(_) => true,
                                None => false,
                            }
                        });
                    }
                }
                for f in d.keys() {
                    if truthy_digest(&run, f).is_some() {
                        holders.entry(f.clone()).or_default().push(id.clone());
                    }
                }
            }
            match runs.get_mut(&id) {
                Some(existing) => merge_value(existing, run, false),
                None => {
                    runs.insert(id, run);
                }
            }
            stats.runs_merged += 1;
        }
    }
    stats.changed_files.sort();
    stats.changed_files.dedup();
    if dry_run || files.is_empty() {
        return Ok(stats);
    }

    // Write atomically, then remove the merged run directories.
    let tmp = db.join(format!(".{DB_FILE}.nacre.{}", std::process::id()));
    {
        let mut f = std::io::BufWriter::new(
            fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?,
        );
        let mut top = Map::new();
        top.insert("runs".into(), Value::Object(runs));
        serde_json::to_writer(&mut f, &Value::Object(top))?;
        f.flush()?;
    }
    fs::rename(&tmp, &main).with_context(|| format!("replacing {}", main.display()))?;
    for p in &files {
        if let Some(dir) = p.parent() {
            fs::remove_dir_all(dir).with_context(|| format!("removing {}", dir.display()))?;
            stats.run_dirs_removed += 1;
        }
    }
    let _ = fs::remove_file(db.join(format!("{DB_FILE}.lock")));
    Ok(stats)
}

/// `Devel::Cover::DB::_merge_hash` / `_merge_array`. With `noadd` (as
/// Structure::merge uses it) scalars are replaced rather than summed.
///
/// Array elements merge position by position and the longer `from` tail is
/// appended. An undef element stays undef even when `from` has a container
/// there: Perl autovivifies only the callee's copy of the reference.
pub(crate) fn merge_value(into: &mut Value, from: Value, noadd: bool) {
    match (into, from) {
        (Value::Object(i), Value::Object(f)) => {
            for (k, fv) in f {
                match i.get_mut(&k) {
                    Some(iv @ Value::Array(_)) => merge_value(iv, fv, noadd),
                    Some(iv @ Value::Object(_)) if fv.is_object() => merge_value(iv, fv, noadd),
                    _ => {
                        i.insert(k, fv);
                    }
                }
            }
        }
        (Value::Array(i), from) => {
            let mut f = match from {
                Value::Array(a) => a.into_iter(),
                _ => Vec::new().into_iter(),
            };
            for iv in i.iter_mut() {
                let Some(fv) = f.next() else { continue };
                match (&mut *iv, fv) {
                    (iv2 @ (Value::Array(_) | Value::Object(_)), fv) => merge_value(iv2, fv, noadd),
                    (Value::Null, Value::Array(_) | Value::Object(_)) => {}
                    (_, Value::Null) => {}
                    (iv2, fv) => match (iv2.as_u64(), fv.as_u64()) {
                        (Some(a), Some(b)) if !noadd => *iv2 = Value::from(a + b),
                        (None, Some(b)) if !noadd && iv2.is_null() => *iv2 = Value::from(b),
                        _ => *iv2 = fv,
                    },
                }
            }
            i.extend(f);
        }
        (into, from) => *into = from,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn merges_like_devel_cover() {
        let mut a = json!({"count": {"f": {"statement": [1, 0, 2]}}, "start": 1});
        merge_value(
            &mut a,
            json!({"count": {"f": {"statement": [1, 1, 1, 5]}}, "start": 2}),
            false,
        );
        assert_eq!(
            a,
            json!({"count": {"f": {"statement": [2, 1, 3, 5]}}, "start": 2})
        );
    }

    #[test]
    fn newer_digest_drops_older_counts() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path();
        let write = |name: &str, run: Value| {
            let d = db.join("runs").join(name);
            fs::create_dir_all(&d).unwrap();
            fs::write(
                d.join(DB_FILE),
                serde_json::to_vec(&json!({"runs": {name: run}})).unwrap(),
            )
            .unwrap();
        };
        write(
            "1.1.1",
            json!({"digests": {"a.pm": "AAA", "b.pm": "BBB"},
                              "count": {"a.pm": {"statement": [1]}, "b.pm": {"statement": [1]}},
                              "vec": {"a.pm": {}}, "collected": ["statement"]}),
        );
        write(
            "2.2.2",
            json!({"digests": {"a.pm": "CCC"}, "count": {"a.pm": {"statement": [3]}},
                              "collected": ["statement"]}),
        );
        let stats = merge_runs(db, false).unwrap();
        assert_eq!(stats.changed_files, vec!["a.pm".to_string()]);
        assert_eq!(stats.run_dirs_removed, 2);
        let merged: Value = serde_json::from_slice(&fs::read(db.join(DB_FILE)).unwrap()).unwrap();
        let r1 = &merged["runs"]["1.1.1"];
        assert!(r1["count"].get("a.pm").is_none() && r1["digests"].get("a.pm").is_none());
        assert!(r1["vec"].get("a.pm").is_none());
        assert_eq!(r1["count"]["b.pm"]["statement"], json!([1]));
        assert_eq!(
            merged["runs"]["2.2.2"]["count"]["a.pm"]["statement"],
            json!([3])
        );
        assert!(!db.join("runs/1.1.1").exists());
    }
}
