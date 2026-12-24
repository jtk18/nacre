//! `nacre report --report html`: nacre's own HTML report.
//!
//! Where `cover`'s pages give every criterion the same weight, these lead
//! with what the tests leave out: which files, whereabouts in them, and in
//! words what was never tried. The figures are Devel::Cover's.
//!
//! The pages are static files that work from disk; the script only adds
//! sorting, filtering and jumping between gaps.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rayon::prelude::*;

use super::notes::{self, LineNotes, Note, Part, Status};
use super::{chopped, perl_print_bytes};
use crate::cover::model::{Cover, FileCover, Names};
use crate::cover::summary::{Counts, Summary};
use crate::perlfmt::perl_str;

/// Starts the tag by which nacre knows its own pages.
pub const GENERATOR: &str = r#"<meta name="generator" content="nacre "#;

const CSS: &str = include_str!("assets/nacre.css");
const JS: &str = include_str!("assets/nacre.js");

/// Criteria with a percentage: name, heading, and what it counts.
const CRITERIA: [(&str, &str, &str); 5] = [
    (
        "statement",
        "Statements",
        "Each statement ran at least once",
    ),
    (
        "branch",
        "Branches",
        "Each if, unless and ?: went both ways",
    ),
    (
        "condition",
        "Conditions",
        "Each way an and, or or // can turn out came up",
    ),
    ("subroutine", "Subs", "Each sub was called"),
    ("pod", "Pod", "Each public sub is documented"),
];

/// Segments at most in a file's strip, so long files stay small.
const STRIP: usize = 200;
/// Lines of context kept around a gap when only gaps are shown.
const CONTEXT: usize = 3;
/// Longest code shown in a note; the rest is in its tooltip.
const NOTE_CODE: usize = 90;

pub struct Options<'a> {
    pub outputdir: &'a Path,
    pub files: &'a [String],
    pub show: &'a [String],
    pub ignore_covered_err: bool,
    pub base: &'a Path,
    pub date: &'a str,
    /// heading, if not the distribution's name
    pub title: Option<&'a str>,
}

struct File<'a> {
    key: &'a str,
    name: String,
    page: String,
    notes: BTreeMap<i64, LineNotes>,
    /// the source's lines; `None` if it can't be read
    source: Option<Vec<String>>,
    counts: Option<&'a BTreeMap<String, Counts>>,
    /// subs never called: line and name
    uncalled: Vec<(i64, Option<String>)>,
}

impl File<'_> {
    fn count(&self, status: Status) -> usize {
        self.notes.values().filter(|l| l.status == status).count()
    }
    /// Has everything in it been tested? Not if nothing is known about it.
    fn complete(&self) -> bool {
        let total = self.counts.and_then(|c| c.get("total"));
        total.and_then(|c| c.total).unwrap_or(0) > 0 && self.untested() == 0
    }
    fn untested(&self) -> i64 {
        self.counts
            .and_then(|c| c.get("total"))
            .and_then(|c| c.error)
            .unwrap_or(0)
    }
    /// The last line with anything recorded: strips stop there, as what
    /// follows is often a long stretch of pod.
    fn length(&self) -> usize {
        self.notes.keys().next_back().map_or(0, |l| *l as usize)
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' => out.push(c),
            // not allowed in HTML
            c if c.is_control() => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
    out
}

/// A path that can wrap after each directory.
fn breaks(path: &str) -> String {
    escape(path).replace('/', "/<wbr>")
}

/// Bytes as text: UTF-8 if they are that, else Latin-1, as Perl reads source.
fn decode(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}

fn thousands(n: usize) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn count_of(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

fn percent(c: Option<&Counts>) -> Option<String> {
    let p = c.filter(|c| c.total.unwrap_or(0) > 0)?.percentage?;
    let s = chopped(p.as_f64()).trim().to_string();
    Some(match s.as_str() {
        "100.0" => "100".into(),
        _ => s,
    })
}

fn status_class(s: Status) -> &'static str {
    match s {
        Status::None => "",
        Status::Covered => "c",
        Status::Partial => "p",
        Status::Missed => "m",
    }
}

/// Unique page names, also where the file system ignores case.
fn page_names(files: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    files
        .iter()
        .map(|f| {
            let slug: String = f
                .chars()
                .map(|c| match c {
                    'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '.' => c,
                    _ => '-',
                })
                .collect();
            let slug = slug.trim_start_matches(['-', '.']);
            // characters are ASCII here; keep the end, which says more
            let slug = &slug[slug.len().saturating_sub(180)..];
            let mut name = slug.to_string();
            let mut n = 1;
            while name.is_empty() || !seen.insert(name.to_lowercase()) {
                n += 1;
                name = format!("{slug}-{n}");
            }
            name + ".html"
        })
        .collect()
}

fn note_html(n: &Note) -> String {
    let mut s = String::new();
    for p in n {
        match p {
            Part::Text(t) => s.push_str(&escape(t)),
            Part::Code(c) if c.chars().count() > NOTE_CODE => {
                let short: String = c.chars().take(NOTE_CODE).collect();
                let _ = write!(
                    s,
                    r#"<code title="{}">{}…</code>"#,
                    escape(c),
                    escape(&short)
                );
            }
            Part::Code(c) => {
                let _ = write!(s, "<code>{}</code>", escape(c));
            }
        }
    }
    s
}

/// A file's lines as runs of one status, each at least one unit wide: the
/// worst status in each of at most `STRIP` equal slices.
fn runs(f: &File) -> (usize, Vec<(usize, usize, Status)>) {
    let len = f.length().max(1);
    let units = len.min(STRIP);
    let mut slices = vec![Status::None; units];
    for (line, l) in &f.notes {
        let i = (*line - 1).max(0) as usize;
        if i < len {
            let s = &mut slices[i * units / len];
            *s = (*s).max(l.status);
        }
    }
    let mut out: Vec<(usize, usize, Status)> = Vec::new();
    for (i, s) in slices.into_iter().enumerate() {
        match out.last_mut() {
            Some((_, n, last)) if *last == s => *n += 1,
            _ => out.push((i, 1, s)),
        }
    }
    (units, out)
}

fn strip(f: &File) -> String {
    let (units, runs) = runs(f);
    let mut s = format!(
        r#"<svg class="strip" viewBox="0 0 {units} 1" preserveAspectRatio="none" role="img" aria-label="{} never run, {} partly tested">"#,
        count_of(f.count(Status::Missed), "line", "lines"),
        f.count(Status::Partial)
    );
    for (x, n, status) in runs {
        if status != Status::None {
            let c = status_class(status);
            let _ = write!(
                s,
                r#"<path class="{c}" d="M{x} {}h{n}V1h-{n}z"/>"#,
                // partial marks are shorter, so they differ without colour
                if status == Status::Partial { ".4" } else { "0" }
            );
        }
    }
    s + "</svg>"
}

fn page(title: &str, root: &str, class: &str, body: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
{GENERATOR}{}">
<title>{}</title>
<link rel="stylesheet" href="{root}nacre.css">
<script src="{root}nacre.js" defer></script>
</head>
<body class="{class}">
{body}</body>
</html>
"#,
        env!("CARGO_PKG_VERSION"),
        escape(title)
    )
}

struct Ctx<'a> {
    o: &'a Options<'a>,
    title: String,
    files: Vec<File<'a>>,
    /// criteria that have figures
    shown: Vec<(&'static str, &'static str, &'static str)>,
    /// indexes into `files`, most untested first
    order: Vec<usize>,
}

/// "It never ran" and "partly tested", as a sentence.
fn in_words(missed: usize, partial: usize, lines: usize) -> String {
    match (missed, partial) {
        _ if lines == 0 => "Nothing was recorded.".into(),
        (0, 0) => "Every line of code ran, every way it can.".into(),
        (0, p) => format!(
            "Every line ran, but {} only partly tested.",
            count_of(p, "line is", "lines are")
        ),
        (m, p) => {
            let mut s = format!(
                "{} of {} never ran",
                thousands(m),
                count_of(lines, "line", "lines")
            );
            if p > 0 {
                let _ = write!(
                    s,
                    ". {} only partly tested",
                    count_of(p, "more is", "more are")
                );
            }
            s + "."
        }
    }
}

/// The headline: the percentage, then on its own line what is missing.
fn lede(total: Option<String>, missed: usize, partial: usize, lines: usize) -> String {
    let words = in_words(missed, partial, lines);
    match total {
        Some(p) => {
            format!("<p class=\"lede\">{p}% covered</p>\n<p class=\"missing\">{words}</p>\n")
        }
        None => format!("<p class=\"missing\">{words}</p>\n"),
    }
}

impl Ctx<'_> {
    fn index(&self, cover: &Cover, summary: &Summary) -> String {
        let mut b = String::new();
        let total = summary.get("Total");
        let get = |c: &str| total.and_then(|t| t.get(c));
        let sum = |s| self.files.iter().map(|f| f.count(s)).sum::<usize>();
        let (missed, partial) = (sum(Status::Missed), sum(Status::Partial));
        let lines = missed + partial + sum(Status::Covered);

        let _ = write!(
            b,
            "<header class=\"intro\">\n<h1>{}</h1>\n{}",
            escape(&self.title),
            lede(percent(get("total")), missed, partial, lines)
        );
        let unknown = self.files.iter().filter(|f| f.notes.is_empty()).count();
        if unknown > 0 && lines > 0 {
            let _ = writeln!(
                b,
                "<p class=\"missing\">Nothing is known about {}: changed since the tests ran, or can't be read.</p>",
                count_of(unknown, "file", "files")
            );
        }
        if !self.shown.is_empty() {
            b.push_str("<table class=\"criteria\">\n<caption class=\"sr\">Coverage by kind</caption>\n<tbody>\n");
            for (key, head, means) in &self.shown {
                let c = get(key);
                let all = c.and_then(|c| c.total).unwrap_or(0);
                let err = c.and_then(|c| c.error).unwrap_or(0);
                let _ = writeln!(
                    b,
                    r#"<tr><th scope="row">{head}</th><td class="n">{}%</td><td class="n">{}</td><td class="means">{means}</td></tr>"#,
                    percent(c).unwrap_or_default(),
                    if err == 0 {
                        format!("all {}", thousands(all as usize))
                    } else {
                        format!(
                            "{} of {} untested",
                            thousands(err as usize),
                            thousands(all as usize)
                        )
                    }
                );
            }
            b.push_str("</tbody>\n</table>\n");
        }
        b.push_str("</header>\n<main>\n");
        self.file_table(&mut b);
        self.uncalled(&mut b);
        b.push_str("</main>\n");

        let run = |k: &str| {
            let v = cover.runs.last().and_then(|r| r.fields.get(k));
            v.and_then(|v| v.as_ref()).map(perl_str).unwrap_or_default()
        };
        let _ = writeln!(
            b,
            "<footer><p>Collected by Devel::Cover in {} on perl {} ({}). Written {} by <a href=\"https://github.com/jtk18/nacre\">nacre {}</a>.</p></footer>",
            count_of(cover.runs.len(), "run", "runs"),
            escape(run("perl").trim_start_matches('v')),
            escape(&run("OS")),
            escape(self.o.date),
            env!("CARGO_PKG_VERSION")
        );
        page(&format!("{} coverage", self.title), "", "index", &b)
    }

    fn file_table(&self, b: &mut String) {
        if self.files.is_empty() {
            b.push_str("<p>No files to report on. Check the --select and --ignore options, and that the tests ran under Devel::Cover.</p>\n");
            return;
        }
        let complete = self.files.iter().filter(|f| f.complete()).count();
        let _ = write!(
            b,
            r#"<section>
<div class="bar"><h2>Files</h2>
<label class="js">Find a file <input type="search" id="find" autocomplete="off" spellcheck="false"></label>
{}</div>
<p class="key"><span><i class="c"></i>tested</span> <span><i class="p"></i>partly tested</span> <span><i class="m"></i>never ran</span> <span class="hint">Each strip is a file from its first line to its last line of code.</span></p>
<div class="wide"><table class="files" id="files">
<thead><tr><th scope="col" data-sort="name">File</th><th scope="col">Where the gaps are</th><th scope="col" class="n" data-sort="untested" aria-sort="descending">Untested</th><th scope="col" class="n" data-sort="total">Total</th>"#,
            if complete > 0 {
                format!(
                    r#"<label class="only"><input type="checkbox" id="hide"> Hide {} fully covered</label>"#,
                    thousands(complete)
                )
            } else {
                String::new()
            }
        );
        for (key, head, _) in &self.shown {
            let _ = write!(
                b,
                r#"<th scope="col" class="n" data-sort="{key}">{head}</th>"#
            );
        }
        b.push_str("</tr></thead>\n<tbody>\n");
        for f in self.order.iter().map(|i| &self.files[*i]) {
            let (dir, base) = match f.name.rfind('/') {
                Some(i) => f.name.split_at(i + 1),
                None => ("", f.name.as_str()),
            };
            let untested = f.untested();
            let _ = write!(
                b,
                r#"<tr{}><th scope="row"><a href="files/{}"><span class="dir">{}</span>{}</a></th><td><a class="map" href="files/{}" tabindex="-1" aria-hidden="true">{}</a></td><td class="n" data-v="{untested}">{}</td>"#,
                if f.complete() { r#" class="done""# } else { "" },
                f.page,
                breaks(dir),
                escape(base),
                f.page,
                strip(f),
                thousands(untested.max(0) as usize)
            );
            for key in ["total"].into_iter().chain(self.shown.iter().map(|s| s.0)) {
                let c = f.counts.and_then(|c| c.get(key));
                let _ = match (percent(c), c.and_then(|c| c.error).unwrap_or(0)) {
                    (Some(p), 0) => write!(b, r#"<td class="n full" data-v="{p}">{p}%</td>"#),
                    (Some(p), e) => write!(
                        b,
                        r#"<td class="n" data-v="{p}" title="{} of {} untested">{p}%</td>"#,
                        thousands(e as usize),
                        thousands(c.and_then(|c| c.total).unwrap_or(0) as usize)
                    ),
                    // nothing of the kind in this file
                    (None, _) => write!(
                        b,
                        r#"<td class="n none" data-v="101"><span class="sr">none</span></td>"#
                    ),
                };
            }
            b.push_str("</tr>\n");
        }
        b.push_str(
            "</tbody>\n</table></div>\n<p id=\"nofiles\" hidden>No file matches.</p>\n</section>\n",
        );
    }

    fn uncalled(&self, b: &mut String) {
        let files: Vec<&File> = self
            .order
            .iter()
            .map(|i| &self.files[*i])
            .filter(|f| !f.uncalled.is_empty())
            .collect();
        if files.is_empty() {
            return;
        }
        let n = files.iter().map(|f| f.uncalled.len()).sum();
        let _ = write!(
            b,
            "<section>\n<h2>{} never called</h2>\n<dl class=\"subs\">\n",
            count_of(n, "sub", "subs")
        );
        for f in files {
            let _ = write!(b, "<div><dt>{}</dt><dd>", breaks(&f.name));
            for (line, name) in &f.uncalled {
                let _ = match name {
                    Some(n) => write!(
                        b,
                        r##"<a href="files/{}#L{line}"><code>{}</code></a> "##,
                        f.page,
                        escape(n)
                    ),
                    None => write!(
                        b,
                        r##"<a href="files/{}#L{line}">anonymous, line {line}</a> "##,
                        f.page
                    ),
                };
            }
            b.push_str("</dd></div>\n");
        }
        b.push_str("</dl>\n</section>\n");
    }

    fn file_page(&self, at: usize) -> String {
        let f = &self.files[self.order[at]];
        let mut b = String::new();
        let (missed, partial) = (f.count(Status::Missed), f.count(Status::Partial));
        let lines = missed + partial + f.count(Status::Covered);
        let gaps = gap_starts(f);

        let _ = write!(
            b,
            r#"<header class="top">
<nav><a href="../index.html">All files in {}</a>"#,
            escape(&self.title)
        );
        // the files in the index's order, as a list to work through
        if let Some(next) = self.order.get(at + 1).map(|i| &self.files[*i]) {
            if next.untested() > 0 {
                let _ = write!(
                    b,
                    r#"<a class="next" href="{}">Next file: {}</a>"#,
                    next.page,
                    escape(next.name.rsplit('/').next().unwrap_or(&next.name))
                );
            }
        }
        let _ = write!(b, "</nav>\n<h1>{}</h1>\n", escape(&f.name));
        if !gaps.is_empty() {
            let _ = write!(
                b,
                r#"<div class="tools"><span class="js"><button type="button" id="prev" title="Shortcut: p">Previous gap</button><button type="button" id="next" title="Shortcut: n">Next gap</button><output id="where">{}</output></span>
<label class="only"><input type="checkbox" id="gaps"> Only show gaps</label></div>
"#,
                count_of(gaps.len(), "gap", "gaps")
            );
        }
        b.push_str("</header>\n<main>\n");
        let total = percent(f.counts.and_then(|c| c.get("total")));
        b.push_str(&lede(total, missed, partial, lines));
        b.push_str("<dl class=\"figures\">");
        for (key, head, _) in &self.shown {
            let c = f.counts.and_then(|c| c.get(*key));
            if let Some(p) = percent(c) {
                let total = c.and_then(|c| c.total).unwrap_or(0);
                let done = total - c.and_then(|c| c.error).unwrap_or(0);
                let _ = write!(
                    b,
                    "<div><dt>{head}</dt><dd>{p}% <span>{} of {}</span></dd></div>",
                    thousands(done.max(0) as usize),
                    thousands(total as usize)
                );
            }
        }
        b.push_str("</dl>\n");
        source(&mut b, f, &gaps, self.o.base);
        b.push_str("</main>\n");
        minimap(&mut b, f);
        page(&format!("{} coverage", f.name), "../", "file", &b)
    }
}

/// The first line of each gap. Lines with gaps belong to one gap when no
/// tested line comes between them.
fn gap_starts(f: &File) -> Vec<i64> {
    let mut out = Vec::new();
    let mut inside = false;
    for (line, l) in &f.notes {
        let gap = l.status >= Status::Partial;
        if gap && !inside {
            out.push(*line);
        }
        inside = gap;
    }
    out
}

/// The strip on its side, as a map of the page: each gap links to its line.
fn minimap(b: &mut String, f: &File) {
    let (units, runs) = runs(f);
    let len = f.length().max(1);
    let _ = write!(
        b,
        r#"<div class="minimap" id="minimap" data-lines="{len}" aria-hidden="true">"#
    );
    for (x, n, status) in runs {
        if status == Status::None {
            continue;
        }
        let style = format!(
            "top:{:.2}%;height:{:.2}%",
            100.0 * x as f64 / units as f64,
            100.0 * n as f64 / units as f64
        );
        let class = status_class(status);
        if status == Status::Covered {
            let _ = write!(b, r#"<i class="{class}" style="{style}"></i>"#);
            continue;
        }
        // the first line with that status in the slices the run covers
        let from = (x * len).div_ceil(units) as i64 + 1;
        let line = f
            .notes
            .range(from..)
            .find(|(_, l)| l.status == status)
            .map_or(from, |(l, _)| *l);
        let _ = write!(
            b,
            r##"<a class="{class}" style="{style}" href="#L{line}" tabindex="-1" title="Line {line}"></a>"##
        );
    }
    b.push_str("</div>\n");
}

fn duration(us: u64) -> String {
    match us {
        0..1_000 => format!("{us} µs"),
        1_000..1_000_000 => format!("{:.1} ms", us as f64 / 1e3),
        _ => format!("{:.2} s", us as f64 / 1e6),
    }
}

fn is_pod_start(l: &str) -> bool {
    l.strip_prefix('=')
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_alphabetic()))
}

struct Source<'a> {
    b: &'a mut String,
    f: &'a File<'a>,
    gaps: HashSet<i64>,
    /// lines near a gap, kept when only gaps are shown
    near: HashSet<usize>,
}

impl Source<'_> {
    fn line(&mut self, n: usize, text: Option<&str>) {
        let l = self.f.notes.get(&(n as i64));
        let mut class = vec!["l"];
        if let Some(l) = l {
            class.push(status_class(l.status));
        }
        if self.gaps.contains(&(n as i64)) {
            class.push("g");
        }
        if self.near.contains(&n) {
            class.push("k");
            if !self.near.contains(&(n.wrapping_sub(1))) {
                class.push("s");
            }
        }
        if text.is_some_and(|t| t.trim_start().starts_with('#')) {
            class.push("r");
        }
        class.retain(|c| !c.is_empty());
        let mut count = String::new();
        if let Some(l) = l {
            if let Some(c) = l.count {
                let mut tip = match c {
                    0 => "Never ran".to_string(),
                    1 => "Ran once".to_string(),
                    c => format!("Ran {} times", thousands(c as usize)),
                };
                if let Some(t) = l.time.filter(|_| c > 0) {
                    let _ = write!(tip, ", taking {}", duration(t));
                }
                if l.exempt {
                    tip.push_str("; marked uncoverable");
                }
                count = format!(r#"<b title="{tip}">{}</b>"#, short_count(c));
            }
        }
        if count.is_empty() {
            count = "<b></b>".into();
        }
        let _ = writeln!(
            self.b,
            r##"<div class="{}" id="L{n}"><a href="#L{n}">{n}</a>{count}<code>{}</code></div>"##,
            class.join(" "),
            escape(text.unwrap_or("").trim_end_matches(['\n', '\r']))
        );
        if let Some(l) = l.filter(|l| !l.notes.is_empty()) {
            let class = status_class(l.status);
            let _ = write!(self.b, r#"<div class="w {class}">"#);
            for n in &l.notes {
                let _ = write!(self.b, "<p>{}</p>", note_html(n));
            }
            self.b.push_str("</div>\n");
        }
    }
}

/// Large counts in few characters: 1234567 as 1.2M.
fn short_count(n: u64) -> String {
    match n {
        0..100_000 => n.to_string(),
        100_000..1_000_000 => format!("{}k", n / 1_000),
        _ => {
            let (d, unit) = if n < 1_000_000_000 {
                (100_000, "M")
            } else {
                (100_000_000, "G")
            };
            format!("{}.{}{unit}", n / d / 10, n / d % 10)
        }
    }
}

fn source(b: &mut String, f: &File, gaps: &[i64], base: &Path) {
    let near = f
        .notes
        .iter()
        .filter(|(_, l)| l.status >= Status::Partial)
        .flat_map(|(n, _)| {
            let n = (*n).max(0) as usize;
            n.saturating_sub(CONTEXT)..=n + CONTEXT
        })
        .collect();
    let mut s = Source {
        b,
        f,
        gaps: gaps.iter().copied().collect(),
        near,
    };
    let Some(lines) = &f.source else {
        let _ = write!(
            s.b,
            "<p class=\"notice\">The source of {} isn't under {}. To see it here, run nacre where the tests ran, or give that directory with --base. These are the lines Devel::Cover recorded:</p>\n<div class=\"src\">\n",
            escape(&f.name),
            escape(&fs::canonicalize(base).unwrap_or(base.into()).display().to_string())
        );
        for n in f.notes.keys() {
            s.line((*n).max(0) as usize, None);
        }
        s.b.push_str("</div>\n");
        return;
    };
    s.b.push_str("<div class=\"src\">\n");
    let recorded = |from: usize, to: usize| f.notes.range(from as i64..=to as i64).next().is_some();
    let mut n = 1;
    let mut end = lines.len();
    while n <= lines.len() {
        let l = lines[n - 1].as_str();
        let ends = |m: &str| l.trim_end() == m;
        // (AutoLoader's subs come after __END__, and do run)
        if (ends("__END__") || ends("__DATA__")) && !recorded(n, lines.len()) {
            end = n - 1;
            break;
        }
        if is_pod_start(l) {
            let to = (n..=lines.len())
                .find(|i| lines[i - 1].starts_with("=cut"))
                .unwrap_or(lines.len());
            // code that looks like pod, in a heredoc say, stays code
            if !recorded(n, to) {
                let _ = write!(
                    s.b,
                    "<details class=\"pod\"><summary>{} of pod</summary><pre>",
                    count_of(to - n + 1, "line", "lines")
                );
                for l in &lines[n - 1..to] {
                    s.b.push_str(&escape(l));
                }
                s.b.push_str("</pre></details>\n");
                n = to + 1;
                continue;
            }
        }
        s.line(n, Some(l));
        n += 1;
    }
    s.b.push_str("</div>\n");
    if end < lines.len() {
        let _ = writeln!(
            s.b,
            "<p class=\"notice\">The {} from {} on are not code, so they're left out.</p>",
            count_of(lines.len() - end, "line", "lines"),
            escape(lines[end].trim_end())
        );
    }
    let beyond: Vec<i64> = f
        .notes
        .range(lines.len() as i64 + 1..)
        .map(|(n, _)| *n)
        .collect();
    if !beyond.is_empty() {
        let _ = write!(
            s.b,
            "<p class=\"notice\">Devel::Cover also recorded {} past the end of the file. Generated code or a #line directive does that, and so does a file edited since the tests ran.</p>\n<div class=\"src\">\n",
            count_of(beyond.len(), "line", "lines")
        );
        for n in beyond {
            s.line(n as usize, None);
        }
        s.b.push_str("</div>\n");
    }
}

fn read_source(o: &Options, names: Names, file: &str) -> Option<Vec<String>> {
    // `cover` can't open non-ASCII names from a JSON database, but the
    // bytes are there
    let b = fs::read(names.path(o.base, file))
        .or_else(|_| fs::read(Names::Bytes.path(o.base, file)))
        .ok()?;
    Some(
        b.split_inclusive(|c| *c == b'\n')
            .map(decode)
            .collect::<Vec<_>>(),
    )
}

/// The distribution's name: what the last run recorded, without the path
/// Devel::Cover falls back on.
fn dist_name(cover: &Cover) -> String {
    let v = cover.runs.last().and_then(|r| r.fields.get("name"));
    let name = v.and_then(|v| v.as_ref()).map(perl_str).unwrap_or_default();
    let name = decode(&perl_print_bytes(&name));
    let last = name.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if last.is_empty() {
        "Test".into()
    } else {
        last.into()
    }
}

/// Write the report; returns the path of its main page.
pub fn write(cover: &Cover, summary: &Summary, o: &Options) -> Result<PathBuf> {
    let known: Vec<&String> = o
        .files
        .iter()
        .filter(|f| cover.files.contains_key(*f))
        .collect();
    let names: Vec<String> = known.iter().map(|f| decode(&perl_print_bytes(f))).collect();
    let files: Vec<File> = known
        .par_iter()
        .zip(names.par_iter())
        .zip(page_names(&names))
        .map(|((key, name), page)| {
            let fc: &FileCover = &cover.files[*key];
            let uncalled = fc
                .subroutine
                .as_ref()
                .filter(|_| o.show.iter().any(|s| s == "subroutine"))
                .into_iter()
                .flatten()
                .flat_map(|(l, v)| v.iter().map(move |s| (l, s)))
                .filter(|(_, s)| s.count == 0 && !super::text::truthy(s.uncoverable.as_deref()))
                .map(|(l, s)| (*l, notes::sub_name(s).map(str::to_string)))
                .collect();
            File {
                key: key.as_str(),
                name: name.clone(),
                page,
                notes: notes::lines(fc, o.show, o.ignore_covered_err),
                source: read_source(o, cover.names, key),
                counts: summary.get(*key),
                uncalled,
            }
        })
        .collect();
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|i| (-files[*i].untested(), files[*i].key));
    let ctx = Ctx {
        o,
        title: o
            .title
            .map(str::to_string)
            .unwrap_or_else(|| dist_name(cover)),
        shown: CRITERIA
            .into_iter()
            .filter(|(c, _, _)| {
                let t = summary.get("Total").and_then(|t| t.get(*c));
                t.is_some_and(|c| c.total.unwrap_or(0) > 0)
            })
            .collect(),
        files,
        order,
    };
    let dir = o.outputdir.join("html");
    fs::create_dir_all(dir.join("files")).with_context(|| format!("creating {}", dir.display()))?;
    let put = |name: &str, body: &str| {
        let path = dir.join(name);
        fs::write(&path, body).with_context(|| format!("writing {}", path.display()))
    };
    put("nacre.css", CSS)?;
    put("nacre.js", JS)?;
    (0..ctx.order.len()).into_par_iter().try_for_each(|at| {
        let f = &ctx.files[ctx.order[at]];
        put(&format!("files/{}", f.page), &ctx.file_page(at))
    })?;
    put("index.html", &ctx.index(cover, summary))?;
    Ok(dir.join("index.html"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_have_names_of_their_own() {
        let files = ["lib/A.pm", "lib-A.pm", "LIB/a.pm", "/x/y.pl", "é"].map(String::from);
        assert_eq!(
            page_names(&files),
            [
                "lib-A.pm.html",
                "lib-A.pm-2.html",
                "LIB-a.pm-3.html",
                "x-y.pl.html",
                "-2.html"
            ]
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(thousands(123), "123");
        assert_eq!(short_count(99_999), "99999");
        assert_eq!(short_count(123_456), "123k");
        assert_eq!(short_count(1_250_000), "1.2M");
        assert_eq!(short_count(3_400_000_000), "3.4G");
    }

    #[test]
    fn text_is_escaped() {
        assert_eq!(
            escape("<a href=\"x\">&\u{0}"),
            "&lt;a href=&quot;x&quot;&gt;&amp;\u{fffd}"
        );
        assert_eq!(decode(b"caf\xe9"), "caf\u{e9}");
        assert_eq!(decode("caf\u{e9}".as_bytes()), "caf\u{e9}");
    }

    fn file(statuses: &[(i64, Status)], len: usize) -> File<'static> {
        File {
            key: "x",
            name: "x".into(),
            page: "x.html".into(),
            notes: statuses
                .iter()
                .map(|(n, s)| {
                    let l = LineNotes {
                        status: *s,
                        ..Default::default()
                    };
                    (*n, l)
                })
                .collect(),
            source: Some(vec!["\n".into(); len]),
            counts: None,
            uncalled: Vec::new(),
        }
    }

    #[test]
    fn strips_never_hide_a_gap() {
        use Status::*;
        let f = file(&[(1, Covered), (2, Missed), (3, Missed), (4, Partial)], 4);
        assert_eq!(
            runs(&f),
            (4, vec![(0, 1, Covered), (1, 2, Missed), (3, 1, Partial)])
        );
        assert_eq!(gap_starts(&f), [2]);
        // one missed line in 10,000
        let mut all: Vec<_> = (1..=10_000).map(|n| (n, Covered)).collect();
        all[4_999].1 = Missed;
        let (units, r) = runs(&file(&all, 10_000));
        assert_eq!(units, STRIP);
        assert_eq!(r.iter().filter(|x| x.2 == Missed).count(), 1);
    }
}
