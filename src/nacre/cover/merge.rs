//! Changing databases. `nacre merge` folds `cover_db/runs/*` into
//! `cover_db/cover.14`, as `Devel::Cover::DB::merge_runs` does, so `cover`
//! (or nacre) can read the merged database later. `cover -write` and
//! `cover -delete` are here too.
//!
//! Runs are kept as generic JSON so fields nacre doesn't otherwise need
//! (`vec`, anything a future Devel::Cover adds) survive unchanged. The
//! structure files are left alone: Devel::Cover re-validates them against
//! the sources on every read anyway.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde_json::{Map, Value};

use super::db::run_files;
use super::format::{detect, Format};
use super::model::Names;
use super::run::{perl_truthy, DB_FILE};
use super::structure::{file_digest, Structure};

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

/// Runs being merged, as `Devel::Cover::DB::merge` does it.
#[derive(Default)]
struct Merged {
    runs: Map<String, Value>,
    /// file -> truthy digest -> ids of the runs holding it
    holders: HashMap<String, HashMap<String, Vec<String>>>,
}

impl Merged {
    /// Merge in the runs of a later database. A file with a newer digest
    /// drops what earlier runs recorded for it.
    fn add(&mut self, from: Map<String, Value>, stats: &mut MergeStats) {
        for run in from.values() {
            let Some(Value::Object(d)) = run.get("digests") else {
                continue;
            };
            for f in d.keys() {
                let (Some(digest), Some(held)) = (truthy_digest(run, f), self.holders.get_mut(f))
                else {
                    continue;
                };
                held.retain(|old, ids| {
                    if *old == digest {
                        return true;
                    }
                    for id in ids {
                        if let Some(r) = self.runs.get_mut(id) {
                            remove_file(r, f);
                        }
                    }
                    stats.changed_files.push(f.clone());
                    false
                });
            }
        }
        for (id, run) in from {
            match self.runs.get_mut(&id) {
                Some(existing) if !run.is_null() => {
                    // the same run again: its digests may change
                    for ids in self.holders.values_mut().flat_map(|h| h.values_mut()) {
                        ids.retain(|i| *i != id);
                    }
                    merge_value(existing, run, false);
                }
                _ => {
                    self.runs.insert(id.clone(), run);
                }
            }
            let run = &self.runs[&id];
            if let Some(Value::Object(d)) = run.get("digests") {
                for f in d.keys() {
                    if let Some(digest) = truthy_digest(run, f) {
                        let held = self.holders.entry(f.clone()).or_default();
                        held.entry(digest).or_default().push(id.clone());
                    }
                }
            }
        }
    }
}

/// A database's `cover.14` with its run directories merged in, and those
/// directories' files.
fn read_merged(db: &Path, stats: &mut MergeStats) -> Result<(Merged, Vec<PathBuf>)> {
    let mut merged = Merged::default();
    let main = db.join(DB_FILE);
    if main.exists() {
        merged.add(read_runs(&main)?, &mut MergeStats::default());
    }
    let files = run_files(db)?;
    let parsed: Vec<Result<Map<String, Value>>> = files.par_iter().map(|p| read_runs(p)).collect();
    for new in parsed {
        let new = new?;
        stats.runs_merged += new.values().filter(|r| !r.is_null()).count();
        merged.add(new, stats);
    }
    Ok((merged, files))
}

/// Write a file so that it is either there whole or not at all.
fn write_atomically(path: &Path, value: &Value) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.nacre.{}", std::process::id()));
    {
        let mut f = std::io::BufWriter::new(
            fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?,
        );
        serde_json::to_writer(&mut f, value)?;
        f.flush()?;
    }
    fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

fn write_runs(db: &Path, runs: Map<String, Value>) -> Result<()> {
    let mut top = Map::new();
    top.insert("runs".into(), Value::Object(runs));
    write_atomically(&db.join(DB_FILE), &Value::Object(top))
}

/// Delete the directories of runs that `cover.14` now holds.
fn remove_runs(files: &[PathBuf], stats: &mut MergeStats) -> Result<()> {
    for dir in files.iter().filter_map(|p| p.parent()) {
        fs::remove_dir_all(dir).with_context(|| format!("removing {}", dir.display()))?;
        stats.run_dirs_removed += 1;
    }
    Ok(())
}

/// Merge every run directory into `db/cover.14` and delete the merged
/// directories. With `dry_run`, only report what would happen.
pub fn merge_runs(db: &Path, dry_run: bool) -> Result<MergeStats> {
    let mut stats = MergeStats::default();
    let (merged, files) = read_merged(db, &mut stats)?;
    stats.changed_files.sort();
    stats.changed_files.dedup();
    if dry_run || files.is_empty() {
        return Ok(stats);
    }
    write_runs(db, merged.runs)?;
    remove_runs(&files, &mut stats)?;
    let _ = fs::remove_file(db.join(format!("{DB_FILE}.lock")));
    Ok(stats)
}

/// The structures in `db` whose source file still is what they describe,
/// by file name, as `Devel::Cover::DB::Structure::read_all` keeps them.
fn structures(db: &Path, base: &Path) -> Result<BTreeMap<String, Value>> {
    let dir = db.join("structure");
    let mut paths = Vec::new();
    if dir.is_dir() {
        for e in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
            let e = e?;
            if !e.file_name().to_string_lossy().contains('.') {
                paths.push(e.path());
            }
        }
    }
    let read: Vec<Result<Option<(String, Value)>>> = paths
        .par_iter()
        .map(|p| {
            let v = Structure::read_value(p)?;
            let text = |k| v.get(k).and_then(Value::as_str);
            let (Some(file), Some(digest)) = (text("file"), text("digest")) else {
                return Ok(None);
            };
            let now = file_digest(&Names::Text.path(base, file));
            let file = file.to_string();
            Ok((now.as_deref() == Some(digest)).then_some((file, v)))
        })
        .collect();
    read.into_iter().filter_map(Result::transpose).collect()
}

/// `cover -write`: write `db`, with its runs and the databases in `extra`
/// merged into it, as the database `into`. Unlike `cover`, which merges the
/// runs of every database it reads where they are, this leaves all but
/// `into` as they were.
pub fn write_db(db: &Path, extra: &[PathBuf], into: &Path, base: &Path) -> Result<()> {
    let mut stats = MergeStats::default();
    let (mut merged, main_files) = read_merged(db, &mut stats)?;
    let mut structure = structures(db, base)?;
    let mut read = vec![(db, main_files)];
    for x in extra {
        let (from, files) = read_merged(x, &mut stats)?;
        merged.add(from.runs, &mut stats);
        for (file, s) in structures(x, base)? {
            match structure.get_mut(&file) {
                Some(have) => merge_value(have, s, true),
                None => {
                    structure.insert(file, s);
                }
            }
        }
        read.push((x, files));
    }

    let dir = into.join("structure");
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    for s in structure.values() {
        if let Some(digest) = s.get("digest").and_then(Value::as_str) {
            write_atomically(&dir.join(digest), s)?;
        }
    }
    write_runs(into, merged.runs)?;
    // Runs that were read from the database just written are in its cover.14
    // now, and would count twice if left.
    let target = fs::canonicalize(into)?;
    for (from, files) in read {
        if fs::canonicalize(from)? == target {
            remove_runs(&files, &mut stats)?;
        }
    }
    Ok(())
}

/// Whether a directory looks like a Devel::Cover database, or could become
/// one: `Devel::Cover::DB::is_valid`. Devel::Cover accepts any file whose
/// name contains "runs" or "structure"; here it must be that. Reports may be
/// in there too: `cover` merges the runs into cover.14 before it writes any,
/// which is how it knows, but nacre leaves them where they are.
pub fn is_valid(db: &Path) -> bool {
    if !db.exists() || db.join(DB_FILE).exists() {
        return true;
    }
    let mut runs = fs::read_dir(db.join("runs"))
        .into_iter()
        .flatten()
        .flatten();
    if runs.any(|r| r.path().join(DB_FILE).exists()) {
        return true;
    }
    let Ok(entries) = fs::read_dir(db) else {
        return false;
    };
    entries.flatten().all(|e| {
        let name = e.file_name();
        let name = name.to_string_lossy();
        matches!(
            &*name,
            "runs" | "structure" | "debuglog" | "digests" | ".AppleDouble"
        ) || name.ends_with(".lock")
    })
}

/// Delete a database directory. A link to one goes too, as with `cover`.
pub fn delete_db(db: &Path) -> Result<()> {
    if db.is_symlink() {
        for e in fs::read_dir(db)? {
            let p = e?.path();
            if p.is_dir() && !p.is_symlink() {
                fs::remove_dir_all(&p)?;
            } else {
                fs::remove_file(&p)?;
            }
        }
        fs::remove_file(db)
    } else {
        fs::remove_dir_all(db)
    }
    .with_context(|| format!("deleting {}", db.display()))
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

    /// A database with one run of `src`, and a structure for it.
    fn database(dir: &Path, name: &str, run: &str, src: &Path, count: u64) -> PathBuf {
        let db = dir.join(name);
        let digest = file_digest(src).unwrap();
        let file = src.to_str().unwrap();
        let put = |p: PathBuf, v: Value| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, serde_json::to_vec(&v).unwrap()).unwrap();
        };
        put(
            db.join("runs").join(run).join(DB_FILE),
            json!({"runs": {run: {"digests": {file: digest}, "collected": ["statement"],
                                  "count": {file: {"statement": [count]}}}}}),
        );
        put(
            db.join("structure").join(&digest),
            json!({"file": file, "digest": digest, "statement": [1]}),
        );
        db
    }

    #[test]
    fn writes_elsewhere_and_leaves_the_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.pl");
        fs::write(&src, "1;\n").unwrap();
        let a = database(dir.path(), "a", "1.1.1", &src, 1);
        let b = database(dir.path(), "b", "2.2.2", &src, 5);
        // stale: its source has changed since
        fs::write(
            a.join("structure/0123"),
            json!({"file": src, "digest": "0123"}).to_string(),
        )
        .unwrap();
        let out = dir.path().join("new/out");
        write_db(&a, std::slice::from_ref(&b), &out, dir.path()).unwrap();
        assert!(a.join("runs/1.1.1").exists() && !a.join(DB_FILE).exists());
        assert!(b.join("runs/2.2.2").exists() && !b.join(DB_FILE).exists());
        let runs = read_runs(&out.join(DB_FILE)).unwrap();
        assert_eq!(runs.keys().collect::<Vec<_>>(), ["1.1.1", "2.2.2"]);
        let kept: Vec<_> = fs::read_dir(out.join("structure")).unwrap().collect();
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn writing_over_an_input_counts_its_runs_once() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.pl");
        fs::write(&src, "1;\n").unwrap();
        for over in ["a", "b"] {
            let a = database(dir.path(), "a", "1.1.1", &src, 1);
            let b = database(dir.path(), "b", "2.2.2", &src, 5);
            write_db(&a, &[b], &dir.path().join(over), dir.path()).unwrap();
            let db = dir.path().join(over);
            assert_eq!(read_runs(&db.join(DB_FILE)).unwrap().len(), 2);
            assert!(run_files(&db).unwrap().is_empty(), "{over}");
            fs::remove_dir_all(dir.path().join("a")).unwrap();
            fs::remove_dir_all(dir.path().join("b")).unwrap();
        }
    }

    #[test]
    fn deletes_only_databases() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("d");
        fs::create_dir_all(d.join("runs/1")).unwrap();
        fs::create_dir_all(d.join("structure")).unwrap();
        fs::write(d.join("cover.14.lock"), "").unwrap();
        assert!(is_valid(&d));
        fs::write(d.join("notes about runs.txt"), "").unwrap();
        assert!(!is_valid(&d));
        fs::create_dir_all(d.join("runs/1.2.3")).unwrap();
        assert!(!is_valid(&d), "a directory called runs isn't enough");
        fs::write(d.join("runs/1.2.3").join(DB_FILE), "{}").unwrap();
        assert!(is_valid(&d), "a report beside runs");
        fs::remove_dir_all(d.join("runs")).unwrap();
        fs::write(d.join(DB_FILE), "{}").unwrap();
        assert!(is_valid(&d));
        assert!(!is_valid(&d.join(DB_FILE)), "a file");
        delete_db(&d).unwrap();
        assert!(!d.exists());
        assert!(is_valid(&d), "nothing there");
    }
}
