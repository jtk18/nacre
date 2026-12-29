//! Databases written one per process, and putting them together.
//!
//! Devel::Cover numbers a file's statements in the order a process walks its
//! subs, and records counts by number; which line a number means is in the
//! file's structure. All processes share one structure file per source file.
//! Each reads it when it starts its walk and adds the subs it alone has, but
//! nothing stops two from doing that at once: both give the same numbers to
//! different subs, the last to finish writes the structure, and the other's
//! counts land on the wrong lines. Code that never ran is then reported as
//! covered.
//!
//! That takes processes that hold different subs of the same file. It is
//! common in batches, where a sub that one test replaces stays replaced, and
//! happens with a process per test too, when a test defines a sub at run
//! time. So each process writes a database of its own
//! (Devel::Nacre::Parts), with a numbering of its own, and [`Parts::fold`]
//! matches them up sub by sub.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde_json::{json, Map, Value};

use super::run::DB_FILE;
use crate::perlfmt::perl_str;
use crate::signals;

/// Where in a database the processes' own ones are.
pub const DIR: &str = "nacre-parts";

/// The lists in a structure file, and the counts that go by their numbers.
const LISTS: [(&str, &[&str]); 5] = [
    ("statement", &["statement", "time"]),
    ("branch", &["branch"]),
    ("condition", &["condition"]),
    ("subroutine", &["subroutine"]),
    ("pod", &["pod"]),
];
const N: usize = LISTS.len();

/// Where something starts, or how long it is, in each list.
type Places = [usize; N];
type Lists = [Vec<Value>; N];

/// What one sub contributes to a file's structure.
struct Segment {
    line: String,
    sub: String,
    from: Places,
    len: Places,
    lists: Lists,
}

/// One stretch of a list, moved: (from, to, length).
type Moves = [Vec<(usize, usize, usize)>; N];

fn number(v: &Value) -> usize {
    match v {
        Value::Number(n) => n.as_u64().unwrap_or(0) as usize,
        Value::String(s) => s.parse().unwrap_or(0),
        _ => 0, // Devel::Cover leaves the first sub's undefined
    }
}

fn list<'a>(st: &'a Value, name: &str) -> &'a [Value] {
    st.get(name)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Take a structure apart, sub by sub, in the order it was walked. Every
/// place in every list belongs to exactly one segment.
///
/// Also says if the lists can be trusted to go with the places. When a sub
/// that belongs to one file has a statement in another (`#line`, or code
/// compiled while a module loads), Devel::Cover counts it in the first and
/// lists it in the second: from there on each file's places are off. Then
/// what a segment lists is a guess.
fn segments(st: &Value) -> (Vec<Segment>, bool) {
    let place = |at: &Value| std::array::from_fn(|i| at.get(LISTS[i].0).map_or(0, number));
    let lens: Places = std::array::from_fn(|i| list(st, LISTS[i].0).len());
    let mut end = lens;
    // what comes before the first sub, if anything does
    let mut starts: Vec<(Places, &str, &str)> = vec![([0; N], "", "")];
    for (line, subs) in st
        .get("start")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        for (sub, all) in subs.as_object().into_iter().flatten() {
            for at in all
                .as_array()
                .into_iter()
                .flatten()
                .filter(|a| a.is_object())
            {
                if line == "-1" {
                    end = place(at); // where the lists end
                } else {
                    starts.push((place(at), line, sub));
                }
            }
        }
    }
    let exact = (0..N).all(|i| end[i] == lens[i]);
    // The walk only ever adds, so no list's start goes down from one sub to
    // the next.
    starts.sort();
    let ends = starts.iter().skip(1).map(|s| s.0).chain([end]);
    let segs = starts
        .iter()
        .zip(ends.collect::<Vec<Places>>())
        .map(|((from, line, sub), to)| {
            let len: Places = std::array::from_fn(|i| to[i].saturating_sub(from[i]));
            Segment {
                line: line.to_string(),
                sub: sub.to_string(),
                from: *from,
                len,
                lists: std::array::from_fn(|i| {
                    let l = list(st, LISTS[i].0);
                    let mut at = from[i];
                    if end[i] != lens[i] {
                        // a sub's line is its first statement's
                        let here = |at: usize| {
                            let v = l.get(at).map(|v| v.get(0).unwrap_or(v));
                            v.is_some_and(|v| perl_str(v) == *line)
                        };
                        let off = (0..=end[i].abs_diff(lens[i]))
                            .flat_map(|d| [at.checked_sub(d), at.checked_add(d)]);
                        at = off.flatten().find(|&at| here(at)).unwrap_or(at);
                    }
                    let at = at.min(l.len());
                    let mut own = l[at..(at + len[i]).min(l.len())].to_vec();
                    // nothing past an undefined entry would be read
                    let last = own.last().or(l.last()).cloned().unwrap_or(json!(0));
                    own.resize(len[i], last);
                    own
                }),
            }
        })
        .filter(|s| s.len.iter().any(|l| *l > 0))
        .collect();
    (segs, exact)
}

/// The same to Perl, whether a number was written as one or as a string.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| same(a, b)))
        }
        (Value::Null, Value::Null) => true,
        (Value::Array(_) | Value::Object(_) | Value::Null, _)
        | (_, Value::Array(_) | Value::Object(_) | Value::Null) => false,
        _ => perl_str(a) == perl_str(b),
    }
}

/// Does each of `a`'s lists begin with `b`'s, or the other way round?
fn overlap(a: &Lists, b: &Lists) -> bool {
    a.iter()
        .zip(b)
        .all(|(a, b)| a.iter().zip(b).all(|(a, b)| same(a, b)))
}

/// A sub in the combined structure.
struct Unit {
    line: String,
    sub: String,
    lists: Lists,
    /// Its place, where runs already recorded go by it.
    fixed: Option<Places>,
    /// Is this what it lists, or a guess? See [`segments`].
    exact: bool,
}

/// How a segment and a unit can be the same sub, best first.
#[derive(Clone, Copy)]
enum Match {
    Whole,
    /// Entry by entry on the same lines. How B::Deparse writes a condition
    /// depends on what else is loaded (`&f($x)` or `f($x)`).
    Lines,
    /// One goes on where the other ends: code evaluated in the middle of a
    /// sub may be recorded with it.
    Longer,
}

impl Unit {
    fn matches(&self, s: &Segment, exact: bool, how: Match) -> bool {
        let len = |i: usize| self.lists[i].len();
        let same_size = (0..N).all(|i| s.len[i] == len(i));
        match how {
            Match::Whole => same_size && (!(exact && self.exact) || overlap(&self.lists, &s.lists)),
            // a line can have several subs without a name of their own
            Match::Lines => {
                let line = |v: &Value| perl_str(v.get(0).unwrap_or(v));
                // Pod::Coverage skips a sub that a mock put back in its glob
                // (perl marks the glob imported), so one process may have no pod
                let sizes = (0..N).all(|i| {
                    s.len[i] == len(i) || LISTS[i].0 == "pod" && (s.len[i] == 0 || len(i) == 0)
                });
                sizes
                    && !matches!(&*s.sub, "" | "__ANON__" | "BEGIN")
                    && self
                        .lists
                        .iter()
                        .zip(&s.lists)
                        .all(|(a, b)| a.iter().zip(b).all(|(a, b)| line(a) == line(b)))
            }
            Match::Longer => {
                overlap(&self.lists, &s.lists)
                    && (self.fixed.is_none() || (0..N).all(|i| s.len[i] <= len(i)))
            }
        }
    }

    /// Take the longer lists and, so that the order the processes ended in
    /// makes no difference, the one of several spellings that sorts first.
    fn learn(&mut self, s: &Segment, exact: bool) {
        if self.fixed.is_some() || !exact {
            return;
        }
        let text = |l: &[Value]| serde_json::to_string(l).unwrap_or_default();
        for (have, new) in self.lists.iter_mut().zip(&s.lists) {
            if new.len() > have.len()
                || new.len() == have.len()
                    && !have.iter().zip(new).all(|(a, b)| same(a, b))
                    && text(new) < text(have)
            {
                have.clone_from(new);
            }
        }
    }
}

#[derive(Default)]
struct Union {
    units: Vec<Unit>,
    by_name: HashMap<(String, String), Vec<usize>>,
    /// Length of the lists that must stay as they are.
    fixed: Places,
}

impl Union {
    /// Match a process's segments with the units there are, adding those
    /// that are new. Several subs may share a line and a name (anonymous
    /// ones, BEGIN blocks), and come in no fixed order, so what is in them
    /// decides; if that is a guess, their lengths. Returns the unit of each
    /// segment.
    fn add(&mut self, segs: &[Segment], exact: bool, fixed: bool) -> Vec<usize> {
        let mut found: Vec<Option<usize>> = vec![None; segs.len()];
        let mut taken = vec![false; self.units.len()];
        for how in [Match::Whole, Match::Lines, Match::Longer] {
            for (s, found) in segs.iter().zip(&mut found) {
                if found.is_some() {
                    continue;
                }
                let named = self.by_name.get(&(s.line.clone(), s.sub.clone()));
                let mut named = named.into_iter().flatten().copied();
                *found = named.find(|&u| !taken[u] && self.units[u].matches(s, exact, how));
                if let Some(u) = *found {
                    taken[u] = true;
                    self.units[u].learn(s, exact);
                }
            }
        }
        segs.iter()
            .zip(found)
            .map(|(s, found)| {
                found.unwrap_or_else(|| {
                    let u = self.units.len();
                    self.units.push(Unit {
                        line: s.line.clone(),
                        sub: s.sub.clone(),
                        lists: s.lists.clone(),
                        fixed: fixed.then_some(s.from),
                        exact,
                    });
                    self.by_name
                        .entry((s.line.clone(), s.sub.clone()))
                        .or_default()
                        .push(u);
                    u
                })
            })
            .collect()
    }

    /// Where each unit starts, and where the lists end.
    fn places(&self) -> (Vec<Places>, Places) {
        let mut end = self.fixed;
        let at = self
            .units
            .iter()
            .map(|u| {
                u.fixed.unwrap_or_else(|| {
                    let at = end;
                    for (end, l) in end.iter_mut().zip(&u.lists) {
                        *end += l.len();
                    }
                    at
                })
            })
            .collect();
        (at, end)
    }
}

/// Combine the structures that processes wrote for one source file with the
/// one there is, if any, whose numbers stay as they are. Returns the
/// combined structure and how each process's numbers change. The structures
/// are taken one at a time: there can be hundreds, and nearly the same.
fn combine(existing: Option<Value>, parts: impl IntoIterator<Item = Value>) -> (Value, Vec<Moves>) {
    let mut union = Union::default();
    let mut collected = [false; N];
    let mut note = |st: &Value| {
        for (c, (name, _)) in collected.iter_mut().zip(LISTS) {
            *c |= st.get(name).is_some();
        }
    };
    if let Some(st) = &existing {
        note(st);
        let (segs, exact) = segments(st);
        // past the lists and past the counts
        union.fixed = std::array::from_fn(|i| {
            let counts = segs.iter().map(|s| s.from[i] + s.len[i]).max();
            list(st, LISTS[i].0).len().max(counts.unwrap_or(0))
        });
        union.add(&segs, exact, true);
    }
    let mut first = existing.clone();
    // per process, its segments: (place, unit, lengths)
    let mut found: Vec<Vec<(Places, usize, Places)>> = Vec::new();
    let mut place = |union: &mut Union, i: usize, segs: Vec<Segment>, exact: bool| {
        let units = union.add(&segs, exact, false);
        found.resize_with(found.len().max(i + 1), Vec::new);
        found[i] = segs
            .iter()
            .zip(units)
            .map(|(s, u)| (s.from, u, s.len))
            .collect();
    };
    // the ones that have to guess can go by the others
    let mut guesses = Vec::new();
    for (i, st) in parts.into_iter().enumerate() {
        note(&st);
        match segments(&st) {
            (segs, true) => place(&mut union, i, segs, true),
            (segs, false) => guesses.push((i, segs)),
        }
        first.get_or_insert(st);
    }
    for (i, segs) in guesses {
        place(&mut union, i, segs, false);
    }
    let (at, end) = union.places();

    let moves = found
        .iter()
        .map(|segs| {
            std::array::from_fn(|i| {
                segs.iter()
                    .map(|(from, u, len)| (from[i], at[*u][i], len[i]))
                    .filter(|m| m.2 > 0)
                    .collect()
            })
        })
        .collect();

    let mut start: BTreeMap<&str, BTreeMap<&str, Vec<Value>>> = BTreeMap::new();
    let place = |p: &Places| -> Value {
        let mut m = Map::new();
        for (i, (name, counts)) in LISTS.iter().enumerate() {
            for c in *counts {
                // Devel::Cover keeps no list of times, and so no place
                let v = if c == name { json!(p[i]) } else { Value::Null };
                m.insert(c.to_string(), v);
            }
        }
        Value::Object(m)
    };
    let mut lists: Lists = std::array::from_fn(|i| vec![Value::Null; end[i]]);
    if let Some(st) = &existing {
        for (i, l) in lists.iter_mut().enumerate() {
            let have = list(st, LISTS[i].0);
            l[..have.len()].clone_from_slice(have);
            if let Some(last) = have.last() {
                l[have.len()..union.fixed[i]].fill(last.clone());
            }
        }
    }
    for (u, at) in union.units.iter().zip(&at) {
        if u.fixed.is_none() {
            for (i, l) in u.lists.iter().enumerate() {
                lists[i][at[i]..at[i] + l.len()].clone_from_slice(l);
            }
        }
        if !u.line.is_empty() {
            let subs = start.entry(&u.line).or_default();
            subs.entry(&u.sub).or_default().push(place(at));
        }
    }
    start.insert("-1", BTreeMap::from([("__COVER__", vec![place(&end)])]));

    let start = json!(start);
    let mut st = first.unwrap_or(Value::Null);
    if let Some(st) = st.as_object_mut() {
        for (((name, _), l), collected) in LISTS.iter().zip(lists).zip(collected) {
            // a list that isn't there means the criterion wasn't collected
            if collected {
                st.insert(name.to_string(), Value::Array(l));
            }
        }
        st.insert("start".into(), start);
    }
    (st, moves)
}

fn renumber(counts: &mut Vec<Value>, moves: &[(usize, usize, usize)]) {
    let mut out = Vec::new();
    for &(from, to, len) in moves {
        for i in 0..len {
            let Some(v) = counts.get_mut(from + i) else {
                break;
            };
            if out.len() <= to + i {
                // undef, as Devel::Cover has for subs a process didn't load
                out.resize(to + i + 1, Value::Null);
            }
            out[to + i] = v.take();
        }
    }
    *counts = out;
}

fn read_json(path: &Path) -> Result<Value> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
}

/// Write a file in one step, so that nobody reads half of it.
fn write_json(path: &Path, v: &Value) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.nacre.{}", std::process::id()));
    fs::write(&tmp, serde_json::to_vec(v)?)
        .and_then(|()| fs::rename(&tmp, path))
        .with_context(|| format!("writing {}", path.display()))
}

/// Entries of a directory that needn't exist, sorted, without dot files and
/// Devel::Cover's lock files.
fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    let mut out = Vec::new();
    for e in rd {
        let e = e?;
        let name = e.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with('.') && !name.ends_with(".lock") {
            out.push(e.path());
        }
    }
    out.sort();
    Ok(out)
}

/// A lock on a file, held until dropped (or until the process ends).
struct Lock(#[allow(dead_code)] fs::File);

impl Lock {
    /// None if somebody else has it and `wait` is false.
    fn take(path: &Path, wait: bool) -> Result<Option<Lock>> {
        let f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        let how = libc::LOCK_EX | if wait { 0 } else { libc::LOCK_NB };
        loop {
            // SAFETY: a plain call on a descriptor we own.
            if unsafe { libc::flock(f.as_raw_fd(), how) } == 0 {
                return Ok(Some(Lock(f)));
            }
            let e = std::io::Error::last_os_error();
            match e.kind() {
                std::io::ErrorKind::Interrupted if !signals::insisted() => {}
                std::io::ErrorKind::WouldBlock => return Ok(None),
                _ => return Err(e).with_context(|| format!("locking {}", path.display())),
            }
        }
    }
}

/// Where the processes of one run write their databases: a directory of its
/// own in `DB/nacre-parts`, as another run may be adding to the same
/// database. Deleted when dropped.
pub struct Parts {
    db: PathBuf,
    dir: PathBuf,
    /// Says that this run is still going.
    _lock: Lock,
}

const LOCK: &str = "run.lock";

impl Parts {
    pub fn new(db: &Path) -> Result<Parts> {
        // Another run may be deleting DB/nacre-parts, empty, right now.
        let mut tries = 0..10;
        loop {
            match Parts::create(db) {
                Err(_) if tries.next().is_some() => {}
                r => return r,
            }
        }
    }

    fn create(db: &Path) -> Result<Parts> {
        let all = db.join(DIR);
        fs::create_dir_all(&all).with_context(|| format!("creating {}", all.display()))?;
        // left by runs that were killed
        for old in entries(&all)? {
            if let Ok(Some(_lock)) = Lock::take(&old.join(LOCK), false) {
                let _ = fs::remove_dir_all(&old);
            }
        }
        // under a name `entries` skips until it is locked
        let mode = fs::metadata(db)?.permissions();
        let new = tempfile::Builder::new()
            .prefix(".run-")
            .permissions(mode)
            .tempdir_in(&all)
            .with_context(|| format!("creating a directory in {}", all.display()))?;
        let lock = Lock::take(&new.path().join(LOCK), true)?.context("locking a new file")?;
        let new = new.keep();
        let name = new.file_name().unwrap_or_default().to_string_lossy();
        let dir = all.join(name.trim_start_matches('.'));
        fs::rename(&new, &dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(Parts {
            db: db.to_path_buf(),
            dir,
            _lock: lock,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Move the databases into the main one: see [`fold`].
    pub fn fold(&self, without: &[(usize, PathBuf)]) -> Result<Vec<String>> {
        // one at a time: each reads and rewrites the structures
        let _lock = Lock::take(&self.db.join("nacre.lock"), true)?;
        fold(&self.db, &self.dir, without)
    }
}

impl Drop for Parts {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
        // if no other run is using it
        let _ = fs::remove_dir(self.db.join(DIR));
    }
}

/// Move the databases that processes wrote under `dir` into `db`. Returns what
/// had to be left out: a process killed while it was writing leaves half a
/// file, and that must not cost the others' coverage.
///
/// `without` are runs to leave out: a process (as Devel::Nacre::Parts puts it
/// in the name of its database) and the test.
fn fold(db: &Path, dir: &Path, without: &[(usize, PathBuf)]) -> Result<Vec<String>> {
    let parts = entries(dir)?;
    if parts.is_empty() {
        return Ok(Vec::new());
    }
    let warnings = Mutex::new(Vec::new());
    let warn = |e: anyhow::Error| {
        let mut w = warnings.lock().unwrap();
        w.push(format!("some coverage is lost: {e:#}"));
    };

    // digest -> the parts with a structure for it
    let mut by_digest: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, p) in parts.iter().enumerate() {
        for s in entries(&p.join("structure"))? {
            let digest = s.file_name().unwrap_or_default().to_string_lossy();
            by_digest.entry(digest.into_owned()).or_default().push(i);
        }
    }
    let dir = db.join("structure");
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let found: Vec<Vec<(usize, &str, Moves)>> = by_digest
        .par_iter()
        .map(|(digest, from)| {
            if signals::insisted() {
                bail!("interrupted");
            }
            let to = dir.join(digest);
            let existing = to.exists().then(|| read_json(&to)).transpose()?;
            let mut read = Vec::new();
            let structures = from.iter().filter_map(|&i| {
                match read_json(&parts[i].join("structure").join(digest)) {
                    Ok(st) => {
                        read.push(i);
                        Some(st)
                    }
                    Err(e) => {
                        warn(e);
                        None
                    }
                }
            });
            let (st, moves) = combine(existing, structures);
            if !moves.is_empty() {
                write_json(&to, &st)?;
            }
            Ok(read
                .into_iter()
                .zip(moves)
                .map(|(i, m)| (i, digest.as_str(), m))
                .collect())
        })
        .collect::<Result<_>>()?;
    // for each part, by digest
    let mut moves: Vec<HashMap<&str, Moves>> = vec![HashMap::new(); parts.len()];
    for (i, digest, m) in found.into_iter().flatten() {
        moves[i].insert(digest, m);
    }

    parts.par_iter().zip(&moves).try_for_each(|(part, moves)| {
        let name = part.file_name().unwrap_or_default().to_string_lossy();
        let process: Option<usize> = name.split_once('-').and_then(|(p, _)| p.parse().ok());
        let unwanted = |r: &Value| {
            without.iter().any(|(p, test)| {
                Some(*p) == process && r["run"].as_str() == Some(&*test.to_string_lossy())
            })
        };
        for run in entries(&part.join("runs"))? {
            if signals::insisted() {
                bail!("interrupted");
            }
            let mut v = match read_json(&run.join(DB_FILE)) {
                Ok(v) => v,
                Err(e) => {
                    warn(e);
                    continue;
                }
            };
            if let Some(runs) = v.get_mut("runs").and_then(Value::as_object_mut) {
                runs.retain(|_, r| !unwanted(r));
                if runs.is_empty() {
                    continue;
                }
            }
            for r in v
                .get_mut("runs")
                .and_then(Value::as_object_mut)
                .into_iter()
                .flat_map(|m| m.values_mut())
            {
                renumber_run(r, moves);
            }
            let to = db.join("runs").join(run.file_name().unwrap_or_default());
            if to.exists() {
                bail!("{} is there already", to.display());
            }
            fs::create_dir_all(&to).with_context(|| format!("creating {}", to.display()))?;
            write_json(&to.join(DB_FILE), &v)?;
        }
        Ok(())
    })?;

    // digest -> file name, for Devel::Cover
    let path = db.join("digests");
    let mut digests = match path.exists().then(|| read_json(&path)).transpose()? {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    for p in &parts {
        let path = p.join("digests");
        match path.exists().then(|| read_json(&path)).transpose() {
            Ok(Some(Value::Object(m))) => {
                for (k, v) in m {
                    digests.entry(k).or_insert(v);
                }
            }
            Ok(_) => {}
            Err(e) => warn(e),
        }
    }
    write_json(&path, &Value::Object(digests))?;
    Ok(warnings.into_inner().unwrap())
}

fn renumber_run(run: &mut Value, moves: &HashMap<&str, Moves>) {
    let digests: HashMap<String, String> = run
        .get("digests")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(f, d)| Some((f.clone(), d.as_str()?.to_string())))
        .collect();
    let Some(count) = run.get_mut("count").and_then(Value::as_object_mut) else {
        return;
    };
    let mut changed = Vec::new();
    count.retain(|file, crits| {
        let Some(m) = digests.get(file).and_then(|d| moves.get(d.as_str())) else {
            // no telling what the numbers mean
            changed.push(file.clone());
            return false;
        };
        if m.iter().flatten().all(|(from, to, _)| from == to) {
            return true;
        }
        changed.push(file.clone());
        for (m, (_, names)) in m.iter().zip(LISTS) {
            for name in names {
                if let Some(Value::Array(a)) = crits.get_mut(*name) {
                    renumber(a, m);
                }
            }
        }
        true
    });
    // The same counts as bits, by the old numbers. Nothing reads them.
    if let Some(vec) = run.get_mut("vec").and_then(Value::as_object_mut) {
        for f in changed {
            vec.remove(&f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A structure as Devel::Cover would write it for these subs:
    /// (line, name, lines of its statements).
    fn structure(subs: &[(i64, &str, &[i64])]) -> Value {
        let (mut statement, mut subroutine) = (Vec::new(), Vec::new());
        let mut start: BTreeMap<String, BTreeMap<String, Vec<Value>>> = BTreeMap::new();
        for (line, name, lines) in subs {
            let at = if statement.is_empty() {
                json!({"statement": null, "subroutine": null, "time": null})
            } else {
                json!({"statement": statement.len(), "subroutine": subroutine.len(), "time": null})
            };
            let subs = start.entry(line.to_string()).or_default();
            subs.entry(name.to_string()).or_default().push(at);
            statement.extend(lines.iter().map(|l| json!(l)));
            subroutine.push(json!([line, name]));
        }
        let end = json!({"statement": statement.len(), "subroutine": subroutine.len()});
        start.insert(
            "-1".into(),
            BTreeMap::from([("__COVER__".into(), vec![end])]),
        );
        json!({"file": "a.pm", "digest": "D", "statement": statement,
               "subroutine": subroutine, "start": start})
    }

    fn counts(m: &Moves, c: &[i64]) -> Vec<Value> {
        let mut v: Vec<Value> = c.iter().map(|c| json!(c)).collect();
        renumber(&mut v, &m[0]);
        v
    }

    #[test]
    fn a_missing_sub_does_not_shift_the_rest() {
        // the second process had replaced "b"
        let whole = structure(&[(1, "a", &[1, 2]), (5, "b", &[5]), (9, "c", &[9, 10])]);
        let less = structure(&[(1, "a", &[1, 2]), (9, "c", &[9, 10])]);
        for parts in [[whole.clone(), less.clone()], [less, whole]] {
            let (st, m) = combine(None, parts.clone());
            let lines = st["statement"].as_array().unwrap();
            assert_eq!(lines.len(), 5);
            for (m, p) in m.iter().zip(&parts) {
                // give each statement its line as its count: they must agree
                let own: Vec<i64> = list(p, "statement")
                    .iter()
                    .map(|l| l.as_i64().unwrap())
                    .collect();
                for (l, c) in lines.iter().zip(counts(m, &own)) {
                    assert!(c.is_null() || c == *l, "{c} counted on line {l}");
                }
            }
            assert_eq!(st["start"]["-1"]["__COVER__"][0]["statement"], 5);
        }
    }

    #[test]
    fn subs_with_one_name_are_told_apart_by_what_is_in_them() {
        let ab = structure(&[(3, "__ANON__", &[3, 4]), (3, "__ANON__", &[3, 7])]);
        let ba = structure(&[(3, "__ANON__", &[3, 7]), (3, "__ANON__", &[3, 4])]);
        let (st, m) = combine(None, [ab, ba]);
        assert_eq!(st["statement"], json!([3, 4, 3, 7]));
        assert_eq!(
            counts(&m[1], &[10, 70, 11, 40]),
            [11, 40, 10, 70].map(|n| json!(n))
        );
    }

    #[test]
    fn numbers_already_in_use_stay() {
        let old = structure(&[(9, "c", &[9]), (1, "a", &[1])]);
        let new = structure(&[(1, "a", &[1]), (5, "b", &[5]), (9, "c", &[9])]);
        let (st, m) = combine(Some(old), [new]);
        assert_eq!(st["statement"], json!([9, 1, 5]));
        assert_eq!(counts(&m[0], &[1, 5, 9]), [9, 1, 5].map(|n| json!(n)));
        assert_eq!(st["start"]["5"]["b"][0]["statement"], 2);
    }

    /// Devel::Cover counted a statement here that it listed under another
    /// file, so everything after it is one place on.
    #[test]
    fn places_that_do_not_go_with_the_lists() {
        let good = structure(&[(1, "a", &[1]), (9, "c", &[9, 10]), (20, "d", &[20])]);
        let mut off = structure(&[
            (1, "a", &[1]),
            (5, "BEGIN", &[5]),
            (9, "c", &[9, 10]),
            (20, "d", &[20]),
        ]);
        off["statement"].as_array_mut().unwrap().remove(1);
        for parts in [vec![good.clone(), off.clone()], vec![off, good]] {
            let swapped = parts[0]["statement"] == parts[1]["statement"]
                && parts[0]["start"]["5"].is_object();
            let (st, m) = combine(None, parts);
            assert_eq!(
                st["statement"].as_array().unwrap()[..4],
                [1, 9, 10, 20].map(|n| json!(n))
            );
            let m = &m[if swapped { 0 } else { 1 }];
            // a, BEGIN, c, c, d: each on its own line
            let c = counts(m, &[1, 5, 9, 10, 20]);
            assert_eq!(c[..4], [1, 9, 10, 20].map(|n| json!(n)));
        }
    }

    #[test]
    fn spelling_makes_no_other_sub() {
        let with = |left: &str| {
            let mut st = structure(&[(1, "a", &[1]), (9, "c", &[9])]);
            st["condition"] = json!([[1, {"left": left}]]);
            for (line, n) in [("9", "c"), ("-1", "__COVER__")] {
                st["start"][line][n][0]["condition"] = json!(1);
            }
            st
        };
        let (x, y) = (with("f($x)"), with("&f($x)"));
        let (one, _) = combine(None, [x.clone(), y.clone()]);
        let (two, _) = combine(None, [y, x]);
        assert_eq!(one["statement"], json!([1, 9]));
        assert_eq!(one["condition"], json!([[1, {"left": "&f($x)"}]]));
        assert_eq!(one, two);
    }

    /// Pod::Coverage leaves out a sub whose glob a mock put back, as perl
    /// marks it imported; and B::Deparse spells a call two ways.
    #[test]
    fn a_sub_without_its_pod_is_the_same_sub() {
        let with = |left: &str, pod: bool| {
            let mut st = structure(&[(1, "a", &[1]), (9, "c", &[9])]);
            st["condition"] = json!([[1, {"left": left}]]);
            st["pod"] = if pod {
                json!([[1, "a"], [9, "c"]])
            } else {
                json!([[9, "c"]])
            };
            st["start"]["9"]["c"][0]["condition"] = json!(1);
            st["start"]["9"]["c"][0]["pod"] = json!(if pod { 1 } else { 0 });
            st["start"]["-1"]["__COVER__"][0]["pod"] = json!(if pod { 2 } else { 1 });
            st["start"]["-1"]["__COVER__"][0]["condition"] = json!(1);
            st
        };
        let (x, y) = (with("f($x)", true), with("&f($x)", false));
        let (one, m) = combine(None, [x.clone(), y.clone()]);
        let (two, _) = combine(None, [y, x]);
        assert_eq!(
            one["subroutine"],
            json!([[1, "a"], [9, "c"]]),
            "no sub twice"
        );
        assert_eq!(one["pod"], json!([[1, "a"], [9, "c"]]));
        assert_eq!(m[1][4], [(0, 1, 1)], "c's pod count goes to c's pod");
        assert_eq!(one, two);
    }

    /// A part's database: the structure of a.pm, and one run directory
    /// with these runs (id, test, files loaded, statement counts).
    fn part(dir: &Path, st: &Value, runs: &[(&str, &str, &[&str], &[i64])]) {
        fs::create_dir_all(dir.join("structure")).unwrap();
        write_json(&dir.join("structure").join("D"), st).unwrap();
        let runs: Map<String, Value> = runs
            .iter()
            .map(|(id, test, loaded, counts)| {
                let run = json!({"run": test, "loaded": loaded, "digests": {"a.pm": "D"},
                                 "count": {"a.pm": {"statement": counts}}});
                (id.to_string(), run)
            })
            .collect();
        let to = dir.join("runs").join(dir.file_name().unwrap());
        fs::create_dir_all(&to).unwrap();
        write_json(&to.join(DB_FILE), &json!({ "runs": runs })).unwrap();
    }

    #[test]
    fn a_fold_keeps_each_run_of_a_batch() {
        let tmp = tempfile::tempdir().unwrap();
        let (db, dir) = (tmp.path().join("db"), tmp.path().join("parts"));
        // a batch of two tests, with --per-test-runs, and a process that
        // did not have sub a
        let both = structure(&[(1, "a", &[1]), (9, "c", &[9])]);
        part(
            &dir.join("p1"),
            &both,
            &[
                ("1.1.1", "t/a.t", &["lib/a.pm", "lib/b.pm"], &[1, 0]),
                ("1.1.2", "t/b.t", &[], &[0, 2]),
            ],
        );
        let some = structure(&[(9, "c", &[9])]);
        part(
            &dir.join("p2"),
            &some,
            &[("2.2.2", "t/c.t", &["lib/a.pm"], &[5])],
        );
        assert_eq!(fold(&db, &dir, &[]).unwrap(), Vec::<String>::new());

        let mut runs = BTreeMap::new();
        for d in entries(&db.join("runs")).unwrap() {
            let v = read_json(&d.join(DB_FILE)).unwrap();
            for (id, run) in v["runs"].as_object().unwrap() {
                runs.insert(id.clone(), run.clone());
            }
        }
        let names: Vec<&str> = runs.values().map(|r| r["run"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            ["t/a.t", "t/b.t", "t/c.t"],
            "every run, each its own"
        );
        assert_eq!(runs["1.1.1"]["loaded"], json!(["lib/a.pm", "lib/b.pm"]));
        assert_eq!(runs["1.1.2"]["loaded"], json!([]));
        assert_eq!(runs["1.1.1"]["count"]["a.pm"]["statement"], json!([1, 0]));
        assert_eq!(runs["1.1.2"]["count"]["a.pm"]["statement"], json!([0, 2]));
        assert_eq!(
            runs["2.2.2"]["count"]["a.pm"]["statement"],
            json!([null, 5]),
            "c's count goes to c"
        );
    }

    /// One process of a batch wrote a run for each of its tests; one of them
    /// was run again on its own.
    #[test]
    fn a_run_that_was_superseded_is_left_out() {
        let top = tempfile::tempdir().unwrap();
        let (db, dir) = (top.path().join("db"), top.path().join("parts"));
        for (part, tests) in [("3-x", &["t/a.t", "t/b.t"][..]), ("4-x", &["t/b.t"])] {
            for (i, test) in tests.iter().enumerate() {
                let name = format!("{part}.{i}");
                let run = dir.join(part).join("runs").join(&name);
                fs::create_dir_all(&run).unwrap();
                let v = json!({"runs": {&name: {"run": test, "count": {}, "digests": {}}}});
                write_json(&run.join(DB_FILE), &v).unwrap();
            }
        }
        let warnings = fold(&db, &dir, &[(3, "t/b.t".into())]).unwrap();
        let runs: Vec<_> = entries(&db.join("runs")).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let names: Vec<_> = runs.iter().map(|r| r.file_name().unwrap()).collect();
        assert_eq!(names, ["3-x.0", "4-x.0"]);
    }

    #[test]
    fn a_longer_version_of_a_sub_is_the_same_sub() {
        let short = structure(&[(1, "a", &[1]), (9, "c", &[9])]);
        let long = structure(&[(1, "a", &[1, 100]), (9, "c", &[9])]);
        let (st, m) = combine(None, [short, long]);
        assert_eq!(st["statement"], json!([1, 100, 9]));
        assert_eq!(counts(&m[0], &[4, 5]), [json!(4), Value::Null, json!(5)]);
    }
}
