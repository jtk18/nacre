//! Reading a Devel::Cover database (`cover_db/`) and turning it into
//! per-file coverage, with the same results as `cover` would compute.
//!
//! What `cover` does, and what we mirror:
//!
//! 1. **merge_runs**: start from `cover_db/cover.14` (earlier merged runs),
//!    then merge each `cover_db/runs/<id>/cover.14` in sorted id order.
//!    Whenever a newer run saw a file with a *different* digest, the
//!    coverage that older runs recorded for that file name is dropped.
//! 2. **cover()**: walk the runs newest first. Each file's counts are
//!    looked up by digest in `cover_db/structure/<digest>`, which is only
//!    trusted while the file on disk still has that digest. The first
//!    (newest) name seen for a digest becomes the file's canonical name, so
//!    the same source loaded via two paths is reported once.
//!
//! `cover` holds every run in memory and, for every run x file x criterion,
//! scans all structures linearly. Here run files are parsed in parallel and
//! folded into one running sum per (file, digest) as they arrive, so memory
//! stays proportional to the code under test rather than the number of runs.
//! Summing first and mapping to lines once gives the same result because
//! every run with a given digest shares the same structure.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rayon::prelude::*;

use super::counts::CritCounts;
use super::model::{Cover, FileCover, Lines, Names, Outcomes, RunMeta, Statement, Subroutine};
use super::run::{for_each_run, perl_truthy, read_db_file, DbFile, Run, DB_FILE};
use super::structure::{file_digest, Structure};
use super::uncoverable::{self, outcome_marks, simple_class, Uncoverable};

#[derive(Debug, Clone)]
pub struct LoadOptions {
    /// The `cover_db` directory.
    pub db: PathBuf,
    /// Further databases merged into the first, like `cover db1 db2 ...`.
    pub extra: Vec<PathBuf>,
    /// Directory that relative file names in the database are resolved
    /// against (where the tests ran). `cover` uses its cwd.
    pub base: PathBuf,
    /// How many run files to parse at once before folding them in.
    pub batch: usize,
    /// `cover -prefer_lib`: report `blib/lib/X` as `lib/X` when that exists.
    pub prefer_lib: bool,
}

impl LoadOptions {
    pub fn new(db: impl Into<PathBuf>) -> Self {
        LoadOptions {
            db: db.into(),
            extra: Vec::new(),
            base: PathBuf::from("."),
            batch: 256,
            prefer_lib: false,
        }
    }
}

/// What Devel::Cover would print while doing the same work.
#[derive(Debug, Default)]
pub struct Diagnostics {
    /// STDERR warnings
    pub warnings: Vec<String>,
    /// Lines `cover` prints to STDOUT while merging (unless -silent), in
    /// order: "Merging database from ..." and "Devel::Cover: Deleting old
    /// coverage for changed file ...".
    pub stdout: Vec<String>,
    /// files whose older coverage was dropped because their digest changed
    pub changed_files: Vec<String>,
    pub runs_read: usize,
}

/// Running sum for one (file name, digest).
#[derive(Debug, Default)]
struct Acc {
    crit: HashMap<String, CritCounts>,
    /// (start, run id) of the newest contributing run, for canonical naming
    newest: Option<(f64, String)>,
}

#[derive(Default)]
struct Fold {
    /// file name -> digest -> sums
    accs: HashMap<String, HashMap<String, Acc>>,
    /// file name -> digest -> number of runs recording that digest. Runs
    /// count even when they contribute no counts (no `collected`, or the
    /// file only in `digests`), because they still trigger deletions.
    holders: HashMap<String, HashMap<String, usize>>,
    collected: HashSet<String>,
    runs: BTreeMap<String, RunMeta>,
    changed: Vec<String>,
    no_digest: HashSet<String>,
    names: Names,
}

const DELETING: &str = "Devel::Cover: Deleting old coverage for changed file ";

impl Fold {
    /// Drop what older runs recorded for `file` under a digest other than
    /// `digest`, printing one message per affected run as Devel::Cover does.
    fn drop_other_digests(&mut self, file: &str, digest: &str, out: &mut Vec<String>) {
        let Some(h) = self.holders.get_mut(file) else {
            return;
        };
        let mut dropped = false;
        h.retain(|d, n| {
            if d == digest {
                return true;
            }
            for _ in 0..*n {
                out.push(format!("{DELETING}{file}"));
            }
            dropped = true;
            false
        });
        if dropped {
            if let Some(a) = self.accs.get_mut(file) {
                a.retain(|d, _| d == digest);
            }
            self.changed.push(file.to_string());
        }
    }

    fn add_run(&mut self, id: String, run: Run, deletes: bool, out: &mut Vec<String>) {
        // merge(): a newer digest for a file drops what older runs recorded.
        let mut digests: Vec<(&String, &str)> = run
            .digests
            .iter()
            .filter_map(|(f, d)| Some((f, d.as_deref().filter(|d| perl_truthy(d))?)))
            .collect();
        digests.sort();
        if deletes {
            for (file, d) in &digests {
                self.drop_other_digests(file, d, out);
            }
        }
        for (file, d) in &digests {
            *self
                .holders
                .entry(file.to_string())
                .or_default()
                .entry(d.to_string())
                .or_default() += 1;
        }

        let start = run.start_num();
        self.runs.insert(id.clone(), run_meta(&id, &run, start));

        let Some(collected) = &run.collected else {
            return;
        };
        self.collected.extend(collected.iter().cloned());

        let key = (start, id);
        let mut run = run;
        let count = std::mem::take(&mut run.count);
        for (file, crits) in count {
            let Some(digest) = run.digest(&file) else {
                self.no_digest.insert(file);
                continue;
            };
            let acc = self
                .accs
                .entry(file)
                .or_default()
                .entry(digest.to_string())
                .or_default();
            add_crits(&mut acc.crit, crits);
            if acc.newest.as_ref().is_none_or(|n| newer(&key, n)) {
                acc.newest = Some(key.clone());
            }
        }
    }

    /// `Devel::Cover::DB::merge` of another whole database into this one.
    fn merge(&mut self, other: Fold, out: &mut Vec<String>) {
        let mut files: Vec<(&String, &HashMap<String, usize>)> = other.holders.iter().collect();
        files.sort_by(|a, b| a.0.cmp(b.0));
        for (file, digests) in files {
            let mut ds: Vec<&String> = digests.keys().collect();
            ds.sort();
            for d in ds {
                self.drop_other_digests(file, d, out);
            }
        }
        for (file, m) in other.holders {
            let h = self.holders.entry(file).or_default();
            for (d, n) in m {
                *h.entry(d).or_default() += n;
            }
        }
        for (file, m) in other.accs {
            let mine = self.accs.entry(file).or_default();
            for (d, acc) in m {
                let a = mine.entry(d).or_default();
                add_crits(&mut a.crit, acc.crit);
                if let Some(k) = acc.newest {
                    if a.newest.as_ref().is_none_or(|n| newer(&k, n)) {
                        a.newest = Some(k);
                    }
                }
            }
        }
        self.collected.extend(other.collected);
        self.runs.extend(other.runs);
        self.changed.extend(other.changed);
        self.no_digest.extend(other.no_digest);
    }
}

fn add_crits(into: &mut HashMap<String, CritCounts>, from: HashMap<String, CritCounts>) {
    for (crit, counts) in from {
        match into.get_mut(&crit) {
            Some(sum) => sum.add(&counts),
            None => {
                into.insert(crit, counts);
            }
        }
    }
}

/// cover() visits runs by start time descending, then id descending.
fn newer(a: &(f64, String), b: &(f64, String)) -> bool {
    match a.0.partial_cmp(&b.0) {
        Some(std::cmp::Ordering::Greater) => true,
        Some(std::cmp::Ordering::Less) => false,
        _ => a.1 > b.1,
    }
}

fn run_meta(id: &str, run: &Run, start: f64) -> RunMeta {
    let mut fields = BTreeMap::new();
    fields.insert("run", run.run.clone());
    fields.insert("perl", run.perl.clone());
    fields.insert("OS", run.os.clone());
    fields.insert("dir", run.dir.clone());
    fields.insert("name", run.name.clone());
    fields.insert("version", run.version.clone());
    fields.insert("abstract", run.abstract_.clone());
    fields.insert("start", run.start.clone());
    fields.insert("finish", run.finish.clone());
    RunMeta {
        id: id.to_string(),
        start,
        fields,
    }
}

/// Run directories under `db/runs`, in merge order. Entries starting with
/// "." are skipped, as Devel::Cover does.
pub fn run_files(db: &Path) -> Result<Vec<PathBuf>> {
    let dir = db.join("runs");
    let rd = match fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    Ok(names
        .into_iter()
        .map(|n| dir.join(n).join(DB_FILE))
        .filter(|p| p.exists())
        .collect())
}

/// Read one database (its cover.14, then its runs/) the way `merge_runs`
/// would, without modifying it.
fn fold_db(db: &Path, batch: usize, diag: &mut Diagnostics) -> Result<Fold> {
    let mut fold = Fold::default();

    // Previously merged runs: no deletions among themselves.
    let main = db.join(DB_FILE);
    if main.exists() {
        let names = for_each_run(&main, batch, |id, run| {
            diag.runs_read += 1;
            if let Some(run) = run {
                fold.add_run(id, run, false, &mut diag.stdout);
            }
        })?;
        fold.names = names;
    }

    // Per-process runs, parsed in parallel, folded in merge order.
    let files = run_files(db)?;
    for chunk in files.chunks(batch.max(1)) {
        let parsed: Vec<Result<DbFile>> = chunk.par_iter().map(|p| read_db_file(p)).collect();
        for (path, parsed) in chunk.iter().zip(parsed) {
            let parsed = match parsed {
                Ok(db) => db,
                Err(e) => {
                    // Devel::Cover warns and carries on with an empty run.
                    diag.warnings.push(format!("{e:#} ({})", path.display()));
                    continue;
                }
            };
            fold.names = parsed.names;
            let mut runs: Vec<_> = parsed
                .runs
                .into_iter()
                .filter_map(|(k, r)| Some((k, r?)))
                .collect();
            runs.sort_by(|a, b| a.0.cmp(&b.0));
            diag.runs_read += runs.len();
            for (id, run) in runs {
                fold.add_run(id, run, true, &mut diag.stdout);
            }
        }
    }
    Ok(fold)
}

pub fn load(opts: &LoadOptions) -> Result<(Cover, Diagnostics)> {
    let mut diag = Diagnostics::default();
    let mut fold = fold_db(&opts.db, opts.batch, &mut diag)?;
    for extra in &opts.extra {
        diag.stdout
            .push(format!("Merging database from {}", extra.display()));
        let other = fold_db(extra, opts.batch, &mut diag)?;
        fold.merge(other, &mut diag.stdout);
    }

    let mut no_digest: Vec<&String> = fold.no_digest.iter().collect();
    no_digest.sort();
    for f in no_digest {
        diag.warnings
            .push(format!("Devel::Cover: Can't find digest for {f}"));
    }
    fold.changed.sort();
    fold.changed.dedup();
    diag.changed_files = std::mem::take(&mut fold.changed);

    let mut runs: Vec<RunMeta> = std::mem::take(&mut fold.runs).into_values().collect();
    runs.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    // cover() stops before doing anything if there's no structure to read.
    let structure_dirs: Vec<PathBuf> = std::iter::once(&opts.db)
        .chain(&opts.extra)
        .map(|d| d.join("structure"))
        .filter(|d| d.is_dir())
        .collect();
    if structure_dirs.is_empty() {
        return Ok((
            Cover {
                runs,
                names: fold.names,
                ..Default::default()
            },
            diag,
        ));
    }

    // Group by digest and pick each digest's canonical name.
    struct ByDigest {
        /// the file name as recorded (uncoverable comments are read from it)
        name: String,
        crit: HashMap<String, CritCounts>,
    }
    let mut by_digest: HashMap<String, ByDigest> = HashMap::new();
    let mut accs: Vec<(String, String, Acc)> = Vec::new();
    for (file, m) in fold.accs {
        for (digest, acc) in m {
            accs.push((file.clone(), digest, acc));
        }
    }
    // Deterministic: newest first; within one run, the smallest name wins
    // (Devel::Cover takes whichever its hash iteration yields first).
    accs.sort_by(|a, b| {
        let (ka, kb) = (a.2.newest.as_ref().unwrap(), b.2.newest.as_ref().unwrap());
        if newer(ka, kb) {
            std::cmp::Ordering::Less
        } else if newer(kb, ka) {
            std::cmp::Ordering::Greater
        } else {
            a.0.cmp(&b.0)
        }
    });
    let mut digest_order = Vec::new();
    for (file, digest, acc) in accs {
        match by_digest.get_mut(&digest) {
            Some(bd) => add_crits(&mut bd.crit, acc.crit),
            None => {
                digest_order.push(digest.clone());
                by_digest.insert(
                    digest,
                    ByDigest {
                        name: file,
                        crit: acc.crit,
                    },
                );
            }
        }
    }

    // Structures (validated against the source on disk) and uncoverable
    // comments, for every digest, in parallel.
    let names = fold.names;
    let resolve = |f: &str| -> PathBuf { names.path(&opts.base, f) };
    type Loaded = (String, Option<Structure>, Uncoverable, Option<String>);
    // A structure that can't be read is an error, as it is to `cover`:
    // without it the file would drop out of the totals.
    let loaded: Vec<Loaded> = digest_order
        .par_iter()
        .map(|digest| {
            let bd = &by_digest[digest];
            let valid = |file: Option<&str>, d: Option<&str>| {
                d == Some(digest.as_str())
                    && file.and_then(|f| file_digest(&resolve(f))).as_deref()
                        == Some(digest.as_str())
            };
            let mut st = None;
            let mut warn = None;
            let stale = || {
                Some(format!(
                    "{} has changed since its coverage was collected, or can't be read: left out",
                    bd.name
                ))
            };
            let there: Vec<PathBuf> = structure_dirs
                .iter()
                .map(|d| d.join(digest))
                .filter(|p| p.exists())
                .collect();
            if there.is_empty() {
                // each criterion warns below
            } else if structure_dirs.len() == 1 {
                let s = Structure::read(&there[0])?;
                if valid(s.file.as_deref(), s.digest.as_deref()) {
                    st = Some(s);
                } else {
                    warn = stale();
                }
            } else {
                // Structure::merge: structures are keyed by the file name
                // they record and merged with _merge_hash(..., "noadd").
                let mut by_name: Vec<(String, serde_json::Value)> = Vec::new();
                for path in &there {
                    let v = Structure::read_value(path)?;
                    let file = v.get("file").and_then(|f| f.as_str()).map(String::from);
                    if !valid(file.as_deref(), v.get("digest").and_then(|d| d.as_str())) {
                        warn = stale();
                        continue;
                    }
                    let file = file.unwrap_or_default();
                    match by_name.iter_mut().find(|(n, _)| *n == file) {
                        Some((_, into)) => crate::cover::merge::merge_value(into, v, true),
                        None => by_name.push((file, v)),
                    }
                }
                // With several names for one digest Devel::Cover picks by
                // hash order; take the first database's.
                if let Some((_, v)) = by_name.into_iter().next() {
                    st = serde_json::from_value(v).ok();
                    warn = None;
                }
            }
            let unc = uncoverable::read_file(&resolve(&bd.name));
            Ok((digest.clone(), st, unc, warn))
        })
        .collect::<Result<_>>()?;

    // Map summed counts onto lines, per canonical file.
    type Part = (Option<Structure>, Uncoverable, HashMap<String, CritCounts>);
    let mut per_file: BTreeMap<String, Vec<Part>> = BTreeMap::new();
    for (digest, st, unc, warn) in loaded {
        if let Some(w) = warn {
            diag.warnings.push(w);
        }
        let bd = by_digest.remove(&digest).unwrap();
        let display = display_name(&bd.name, opts.prefer_lib, &resolve);
        per_file
            .entry(display)
            .or_default()
            .push((st, unc, bd.crit));
    }

    let built: Vec<(String, FileCover, Vec<String>)> = per_file
        .into_par_iter()
        .map(|(name, parts)| {
            let mut fc = FileCover::default();
            let mut warns = Vec::new();
            for (st, unc, crit) in parts {
                let mut crits: Vec<_> = crit.into_iter().collect();
                crits.sort_by(|a, b| a.0.cmp(&b.0));
                for (c, counts) in crits {
                    match &st {
                        Some(st) if st.lines(&c).is_some() => {
                            add_criterion(&mut fc, st, &unc, &c, &counts)
                        }
                        _ => warns.push(format!(
                            "Devel::Cover: Warning: can't locate structure for {c} in {name}"
                        )),
                    }
                }
            }
            (name, fc, warns)
        })
        .collect();

    let mut cover = Cover {
        runs,
        names,
        ..Default::default()
    };
    cover.collected = fold.collected.into_iter().collect();
    for (name, fc, warns) in built {
        diag.warnings.extend(warns);
        cover.files.insert(name, fc);
    }
    Ok((cover, diag))
}

/// `-prefer_lib`: `blib/lib/X` is reported as `lib/X` if that file exists.
fn display_name(name: &str, prefer_lib: bool, resolve: &dyn Fn(&str) -> PathBuf) -> String {
    if prefer_lib {
        if let Some(rest) = name.strip_prefix("blib/") {
            if resolve(rest).exists() {
                return rest.to_string();
            }
        }
    }
    name.to_string()
}

/// Number of positions Devel::Cover would process: it stops at the first
/// position with no structure entry.
fn effective_len(lines: &[Option<i64>], counts: usize) -> usize {
    let defined = lines
        .iter()
        .position(|l| l.is_none())
        .unwrap_or(lines.len());
    defined.min(counts)
}

/// Positions -> (line, nth on line), in order.
fn positions(lines: &[Option<i64>], len: usize) -> Vec<(i64, usize)> {
    let mut seen: HashMap<i64, usize> = HashMap::new();
    lines[..len]
        .iter()
        .map(|l| {
            let l = l.unwrap();
            let n = seen.entry(l).or_insert(0);
            let r = (l, *n);
            *n += 1;
            r
        })
        .collect()
}

fn slot<T: Default>(lines: &mut Lines<T>, l: i64, n: usize) -> (&mut T, bool) {
    let v = lines.entry(l).or_default();
    let fresh = v.len() <= n;
    if fresh {
        v.resize_with(n + 1, T::default);
    }
    (&mut v[n], fresh)
}

fn truthy_opt(s: &Option<String>) -> bool {
    s.as_deref().is_some_and(perl_truthy)
}

fn add_criterion(
    fc: &mut FileCover,
    st: &Structure,
    unc: &Uncoverable,
    crit: &str,
    counts: &CritCounts,
) {
    let lines = st.lines(crit).unwrap();
    let len = effective_len(&lines, counts.len());
    let pos = positions(&lines, len);
    let uc = unc.get(crit);
    match crit {
        "statement" => {
            let CritCounts::Scalar(c) = counts else {
                return;
            };
            let cc = fc.statement.get_or_insert_with(Default::default);
            for (i, &(l, n)) in pos.iter().enumerate() {
                let (s, _): (&mut Statement, _) = slot(cc, l, n);
                s.count = s.count.saturating_add(c[i]);
                if !truthy_opt(&s.uncoverable) {
                    if let Some(class) = simple_class(uc, l, n) {
                        s.uncoverable = Some(class.to_string());
                    }
                }
            }
        }
        "time" => {
            let CritCounts::Scalar(c) = counts else {
                return;
            };
            let cc = fc.time.get_or_insert_with(Default::default);
            for (i, &(l, n)) in pos.iter().enumerate() {
                let (t, _) = slot(cc, l, n);
                *t = t.saturating_add(c[i]);
            }
        }
        "subroutine" | "pod" => {
            let CritCounts::Scalar(c) = counts else {
                return;
            };
            let infos = if crit == "pod" {
                st.pod.as_ref()
            } else {
                st.subroutine.as_ref()
            }
            .unwrap();
            let cc = if crit == "pod" {
                fc.pod.get_or_insert_with(Default::default)
            } else {
                fc.subroutine.get_or_insert_with(Default::default)
            };
            for (i, &(l, n)) in pos.iter().enumerate() {
                let (s, fresh): (&mut Subroutine, _) = slot(cc, l, n);
                s.count = s.count.saturating_add(c[i]);
                if fresh {
                    s.name = infos[i].info.0.clone();
                }
                if !truthy_opt(&s.uncoverable) {
                    if let Some(class) = simple_class(uc, l, n) {
                        s.uncoverable = Some(class.to_string());
                    }
                }
            }
        }
        "branch" | "condition" => {
            let c = counts.to_vector();
            let cc = if crit == "branch" {
                fc.branch.get_or_insert_with(Default::default)
            } else {
                fc.condition.get_or_insert_with(Default::default)
            };
            for (i, &(l, n)) in pos.iter().enumerate() {
                let (o, fresh): (&mut Outcomes, _) = slot(cc, l, n);
                if fresh {
                    o.counts = c[i].clone();
                    if crit == "branch" {
                        o.text = st.branch.as_ref().unwrap()[i].info.text.clone();
                    } else {
                        let info = &st.condition.as_ref().unwrap()[i].info;
                        o.left = info.left.clone();
                        o.op = info.op.clone();
                        o.right = info.right.clone();
                        o.type_ = info.type_.clone();
                    }
                } else {
                    // Later adds touch outcomes 0 and 1 always, 2 and 3 if present.
                    let add = &c[i];
                    let upto = add.len().clamp(2, 4);
                    if o.counts.len() < upto {
                        o.counts.resize(upto, 0);
                    }
                    for (k, v) in add.iter().take(4).enumerate() {
                        o.counts[k] = o.counts[k].saturating_add(*v);
                    }
                }
                for (idx, class) in outcome_marks(uc, l, n) {
                    if o.uncoverable.len() <= idx {
                        o.uncoverable.resize(idx + 1, None);
                    }
                    if !truthy_opt(&o.uncoverable[idx]) {
                        o.uncoverable[idx] = Some(class.to_string());
                    }
                }
            }
        }
        _ => {}
    }
}
