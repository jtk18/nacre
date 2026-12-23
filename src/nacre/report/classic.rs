//! `cover -report html`: the pages of Devel::Cover::Report::Html_minimal.
//!
//! The markup is `cover`'s, byte for byte, apart from the comment saying
//! what generated it. The stylesheet is nacre's own.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use rayon::prelude::*;
use regex::{bytes, Regex};

use super::entities::NAMED;
use super::text::Outcome;
use super::truth_table::{self, show, Table};
use super::{chopped, perl_print_bytes};
use crate::cover::model::{Cover, FileCover, Lines, Names, Outcomes, Subroutine};
use crate::cover::summary::{err_chk, Counts, Summary, CRITERIA, CRITERIA_SHORT};
use crate::perlfmt::perl_str;

const CSS: &str = include_str!("assets/classic.css");

/// Html_minimal's options, with its defaults.
#[derive(Debug, Clone)]
pub struct Layout {
    pub outputfile: String,
    pub title: String,
    /// show pod and blank lines
    pub pod: bool,
    /// show what follows `__END__` or `__DATA__`
    pub data: bool,
    /// branch and condition detail in the file page, not in pages of its own
    pub unified: bool,
    /// percentages below which a figure is c0, c1 and c2
    pub thresholds: [f64; 3],
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            outputfile: "coverage.html".into(),
            title: "Coverage Summary".into(),
            pod: true,
            data: false,
            unified: false,
            thresholds: [75.0, 90.0, 100.0],
        }
    }
}

pub struct Options<'a> {
    /// the database, as `cover` prints it
    pub db: &'a str,
    pub outputdir: &'a Path,
    pub files: &'a [String],
    pub show: &'a [String],
    pub ignore_covered_err: bool,
    pub base: &'a Path,
    /// the report's date, already formatted
    pub date: &'a str,
    pub layout: &'a Layout,
}

struct Page(Vec<u8>);

impl Page {
    /// One Perl `print`, which picks its encoding per call.
    fn print(&mut self, s: &str) {
        self.0.extend(perl_print_bytes(s));
    }
}

struct Ctx<'a> {
    o: &'a Options<'a>,
    /// file -> page name without `.html`
    pages: HashMap<&'a str, String>,
    names: Names,
    /// criteria shown, and their headings
    show: Vec<&'static str>,
    heads: Vec<&'static str>,
    summary: &'a Summary,
}

/// `s/\W/-/g`. Perl uses Unicode rules only for a character string.
fn page_name(file: &str, names: Names) -> String {
    let re = match names {
        Names::Bytes => r"[^0-9A-Za-z_]",
        Names::Text => r"\W",
    };
    Regex::new(re).unwrap().replace_all(file, "-").into_owned()
}

/// HTML::Entities::encode_entities, for one character.
fn entity(c: char, out: &mut String) {
    let n = c as u32;
    if matches!(c, '\n' | '\r' | '\t' | ' ' | '!' | '#'..='%' | '('..=';' | '=' | '?'..='~') {
        out.push(c);
    } else if let Ok(i) = NAMED.binary_search_by_key(&n, |e| e.0) {
        out.push('&');
        out.push_str(NAMED[i].1);
        out.push(';');
    } else if n < 256 {
        out.push_str(&format!("&#{n};"));
    } else {
        out.push_str(&format!("&#x{n:X};"));
    }
}

/// Html_minimal's escape_HTML: entities, tabs to spaces (counting columns
/// after escaping, as it does), and runs of spaces kept with `&nbsp;`.
fn escape(text: impl Iterator<Item = char>) -> String {
    let mut s = String::new();
    for c in text {
        entity(c, &mut s);
    }
    if s.ends_with('\n') {
        s.pop();
    }
    let mut lines: Vec<String> = s.split('\n').map(line).collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

fn line(l: &str) -> String {
    let mut spaced = String::with_capacity(l.len());
    let mut col = 0;
    let mut chars = l.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\t' {
            spaced.push(c);
            col += 1;
            continue;
        }
        let mut n = 8;
        while chars.next_if_eq(&'\t').is_some() {
            n += 8;
        }
        n -= col % 8;
        spaced.extend(std::iter::repeat_n(' ', n));
        col += n;
    }
    let mut out = String::with_capacity(spaced.len());
    let mut run = 0;
    for c in spaced.chars().chain(['\0']) {
        if c == ' ' {
            run += 1;
            continue;
        }
        match run {
            0 => {}
            1 => out.push(' '),
            n => out.extend(std::iter::repeat_n("&nbsp;", n)),
        }
        run = 0;
        out.push(c);
    }
    out.pop();
    out
}

fn escape_str(s: Option<&str>) -> String {
    escape(s.unwrap_or("").chars())
}

fn escape_bytes(b: &[u8]) -> String {
    escape(b.iter().map(|&c| c as char))
}

fn bclass(covered: bool) -> &'static str {
    if covered {
        "c3"
    } else {
        "c0"
    }
}

/// `<table>` for a truth table, as Truth_Table::html writes it.
fn table_html(t: &Table) -> String {
    let mut s = String::from("<table><tr>");
    let columns = t.rows.first().map_or(0, |r| r.inputs.len());
    for head in ('A'..='Z').take(columns) {
        s.push_str(&format!("<th>{head}</th>"));
    }
    s.push_str("<th>dec</th></tr>");
    for r in &t.rows {
        let c = bclass(r.covered);
        s.push_str(&format!(r#"<tr align="center"><td class="{c}">"#));
        let sep = format!(r#"</td><td class="{c}">"#);
        let mut cells: Vec<&str> = r.inputs.iter().map(|i| show(*i)).collect();
        cells.push(show(Some(r.result)));
        s.push_str(&cells.join(&sep));
        s.push_str("</td></tr>");
    }
    s.push_str("</table>");
    s
}

/// One figure in a line's cell.
struct Figure {
    class: Option<&'static str>,
    title: Option<String>,
    /// what is shown, or in a unified report what replaces it
    text: String,
    detail: Option<String>,
}

impl Ctx<'_> {
    fn pclass(&self, p: f64, error: bool) -> &'static str {
        let t = self.o.layout.thresholds;
        match p {
            _ if !error => "c3",
            p if p < t[0] => "c0",
            p if p < t[1] => "c1",
            p if p < t[2] => "c2",
            _ => "c3",
        }
    }

    fn link(&self, file: &str, kind: &str, line: Option<i64>) -> Option<String> {
        let mut s = self.pages.get(file)?.clone();
        if !kind.is_empty() {
            s.push_str("--");
            s.push_str(kind);
        }
        s.push_str(".html");
        if let Some(l) = line {
            s.push_str(&format!("#L{l}"));
        }
        Some(s)
    }

    fn header(&self, p: &mut Page, title: &str) {
        p.print(&format!(
            r#"<!DOCTYPE html
     PUBLIC "-//W3C//DTD XHTML 1.0 Transitional//EN"
     "https://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd">
<html xmlns="https://www.w3.org/1999/xhtml">
<!--
Generated by nacre {} (https://github.com/jtk18/nacre), in the layout of
Devel::Cover's html report.
-->
<head>
    <meta http-equiv="Content-Type" content="text/html; charset=utf-8"></meta>
    <meta http-equiv="Content-Language" content="en-us"></meta>
    <link rel="stylesheet" type="text/css" href="cover.css"></link>
    <link rel="stylesheet" type="text/css" href="cover.css"></link>
    <title>{title}</title>
</head>
"#,
            env!("CARGO_PKG_VERSION")
        ));
    }

    fn top(&self, p: &mut Page, title: &str, file: &str, criterion: &str) {
        let c = self.counts(file, criterion);
        let pct = c.and_then(|c| c.percentage).map_or(0.0, |n| n.as_f64());
        let pct = format!("{pct:.1}");
        let error = c.and_then(|c| c.error).unwrap_or(0) != 0;
        let class = self.pclass(pct.parse().unwrap(), error);
        self.header(p, &format!("{title}: {file}"));
        p.print(&format!(
            r#"<body>
<h1>{title}</h1>
<table>
<tr><td class="h" align="right">File:</td><td align="left">{file}</td></tr>
<tr><td class="h" align="right">Coverage:</td><td align="left" class="{class}">{pct}%</td></tr>
</table>
<div><br/></div>
<table>
"#
        ));
    }

    fn counts(&self, file: &str, criterion: &str) -> Option<&Counts> {
        self.summary.get(file)?.get(criterion)
    }

    /// The figures for one criterion on one line.
    fn figures(&self, fc: &FileCover, criterion: &str, line: i64) -> Vec<Figure> {
        fn at<T>(lines: &Option<Lines<T>>, line: i64) -> &[T] {
            lines
                .as_ref()
                .and_then(|l| l.get(&line))
                .map_or(&[], Vec::as_slice)
        }
        let ice = self.o.ignore_covered_err;
        let count = |n: u64, unc: &Option<String>| Figure {
            class: Some(bclass(!err_chk(n != 0, unc.as_deref(), ice) || n != 0)),
            title: None,
            text: n.to_string(),
            detail: None,
        };
        match criterion {
            "statement" => at(&fc.statement, line)
                .iter()
                .map(|s| count(s.count, &s.uncoverable))
                .collect(),
            "subroutine" => at(&fc.subroutine, line)
                .iter()
                .map(|s| count(s.count, &s.uncoverable))
                .collect(),
            "pod" => at(&fc.pod, line)
                .iter()
                .map(|s| count(u64::from(s.count != 0), &s.uncoverable))
                .collect(),
            "time" => at(&fc.time, line)
                .iter()
                .map(|t| Figure {
                    class: None,
                    title: None,
                    text: t.to_string(),
                    detail: None,
                })
                .collect(),
            "branch" => at(&fc.branch, line)
                .iter()
                .map(|b| {
                    let o = Outcome::new(b, "branch");
                    let pct: f64 = o.percentage().trim().parse().unwrap();
                    let [t, f] = [0, 1].map(|i| o.counts.get(i).is_some_and(|c| *c != 0));
                    Figure {
                        class: Some(self.pclass(pct, o.errors(ice) > 0)),
                        title: Some(format!(
                            "{}/{}",
                            if t { "T" } else { "-" },
                            if f { "F" } else { "-" }
                        )),
                        text: format!("{pct:.0}"),
                        detail: Some(format!(
                            r#"<table width="100%"><tr><td class="{}">T</td><td class="{}">F</td></tr></table>"#,
                            bclass(t),
                            bclass(f)
                        )),
                    }
                })
                .collect(),
            "condition" => truth_table::tables(at(&fc.condition, line))
                .iter()
                .map(|t| Figure {
                    // Devel::Cover counts every table as having errors
                    class: Some(self.pclass(t.percentage(), true)),
                    title: None,
                    text: format!("{:.0}", t.percentage()),
                    detail: Some(table_html(t)),
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    fn file_page(&self, file: &str, fc: &FileCover) -> Result<Option<Vec<u8>>> {
        let src = match fs::read(self.names.path(self.o.base, file)) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("Can't read file '{file}' [{e}]");
                return Ok(None);
            }
        };
        let layout = self.o.layout;
        let mut p = Page(Vec::with_capacity(src.len() * 4));
        self.top(&mut p, "File Coverage", file, "total");
        let mut heads = vec!["line"];
        heads.extend(&self.heads);
        heads.push("code");
        head_row(&mut p, &heads, None);

        let use_autoloader = bytes::Regex::new(r"(?-u)use\s+AutoLoader").unwrap();
        let pod = bytes::Regex::new(r"^=(pod|head|over|item|begin|for)").unwrap();
        let blank = |l: &[u8]| l.iter().all(|c| matches!(c, b' ' | 9..=13));
        let span = self.heads.len();
        let block = |p: &mut Page, from: usize, to: usize, src: &[u8]| {
            p.print(&format!(
                r#"<tr><td class="h">{from} - {to}</td><td colspan="{span}"></td><td class="s"><pre>{}</pre></td></tr>"#,
                escape_bytes(src)
            ));
            p.print("\n");
        };
        let mut autoloader = false;
        let lines: Vec<&[u8]> = src.split_inclusive(|&b| b == b'\n').collect();
        let mut i = 0;
        while i < lines.len() {
            let l = lines[i];
            i += 1;
            let n = i; // the line's number
            autoloader = autoloader || use_autoloader.is_match(l);
            if !autoloader && (l.starts_with(b"__END__") || l.starts_with(b"__DATA__")) {
                if layout.data {
                    block(&mut p, n, lines.len(), &lines[n - 1..].concat());
                }
                break;
            }
            if pod.is_match(l) {
                while i < lines.len() {
                    i += 1;
                    if lines[i - 1].starts_with(b"=cut") {
                        break;
                    }
                }
                if layout.pod {
                    block(&mut p, n, i, &lines[n - 1..i].concat());
                }
                continue;
            }
            if blank(l) {
                if layout.pod {
                    p.print(&format!(
                        r#"<tr><td class="h">{n}</td><td colspan="{}"></td></tr>"#,
                        span + 1
                    ));
                }
                continue;
            }
            p.print(&format!(r#"<tr><td class="h">{n}</td>"#));
            for c in &self.show {
                p.print("<td>");
                for f in self.figures(fc, c, n as i64) {
                    let detail = f.detail.as_ref().filter(|_| layout.unified);
                    if let Some(d) = detail {
                        p.print(&format!("<div>{d}</div>"));
                        continue;
                    }
                    let mut s = String::from("<div");
                    if let Some(c) = f.class {
                        s.push_str(&format!(r#" class="{c}""#));
                    }
                    if let Some(t) = f.title {
                        s.push_str(&format!(r#" title="{t}""#));
                    }
                    s.push('>');
                    let link = has_page(c).then(|| self.link(file, c, Some(n as i64)));
                    match link.flatten() {
                        Some(l) => s.push_str(&format!(r#"<a href="{l}">{}</a>"#, f.text)),
                        None => s.push_str(&f.text),
                    }
                    s.push_str("</div>");
                    p.print(&s);
                }
                p.print("</td>");
            }
            p.print(&format!(r#"<td class="s">{}</td></tr>"#, escape_bytes(l)));
            p.print("\n");
        }
        p.print(END);
        Ok(Some(p.0))
    }

    fn branch_page(&self, file: &str, data: &Lines<Outcomes>) -> Vec<u8> {
        let mut p = Page(Vec::new());
        self.top(&mut p, "Branch Coverage", file, "branch");
        head_row(
            &mut p,
            &["line", "%", "coverage", "branch"],
            Some("coverage"),
        );
        for (line, list) in data {
            for (n, b) in list.iter().enumerate() {
                let o = Outcome::new(b, "branch");
                let pct: f64 = o.percentage().trim().parse().unwrap();
                let hit = |i: usize| bclass(o.counts.get(i).is_some_and(|c| *c != 0));
                p.print(&format!(
                    r#"<tr><td class="h">{}</td><td class="{}">{pct:.0}</td><td class="{}">T</td><td class="{}">F</td><td class="s">{}</td></tr>"#,
                    anchor(n, *line),
                    self.pclass(pct, o.errors(self.o.ignore_covered_err) > 0),
                    hit(0),
                    hit(1),
                    escape_str(b.text.as_deref())
                ));
                p.print("\n");
            }
        }
        p.print(END);
        p.0
    }

    fn condition_page(&self, file: &str, data: &Lines<Outcomes>) -> Vec<u8> {
        let mut p = Page(Vec::new());
        self.top(&mut p, "Condition Coverage", file, "condition");
        head_row(&mut p, &["line", "%", "coverage", "condition"], None);
        for (line, list) in data {
            for (n, t) in truth_table::tables(list).iter().enumerate() {
                p.print(&format!(
                    r#"<tr><td class="h">{}</td><td class="{}">{:.0}</td><td><div>{}</div></td><td class="s">{}</td></tr>"#,
                    anchor(n, *line),
                    self.pclass(t.percentage(), true),
                    t.percentage(),
                    table_html(t),
                    escape_str(Some(&t.expr))
                ));
                p.print("\n");
            }
        }
        p.print(END);
        p.0
    }

    fn subroutine_page(&self, file: &str, data: &Lines<Subroutine>) -> Vec<u8> {
        let mut p = Page(Vec::new());
        self.top(&mut p, "Subroutine Coverage", file, "subroutine");
        head_row(&mut p, &["line", "subroutine"], None);
        for (line, list) in data {
            for (n, s) in list.iter().enumerate() {
                let hit = s.count != 0;
                let error = err_chk(hit, s.uncoverable.as_deref(), self.o.ignore_covered_err);
                p.print(&format!(
                    r#"<tr><td class="h">{}</td><td class="{}"><div class="s">{}</div></td></tr>"#,
                    anchor(n, *line),
                    self.pclass(if hit { 100.0 } else { 0.0 }, error),
                    escape_str(s.name.as_deref())
                ));
                p.print("\n");
            }
        }
        p.print(END);
        p.0
    }

    fn summary_page(&self, cover: &Cover) -> Vec<u8> {
        let mut p = Page(Vec::new());
        let layout = self.o.layout;
        let num = |n: f64| format!("{n}");
        let [c0, c1, c2] = layout.thresholds;
        let below = |n: f64| format!("{} {}%", if n > 0.0 { "&lt;" } else { "=" }, num(n));
        let from = format!("{}= {}%", if c2 < 100.0 { "&gt;" } else { "" }, num(c2));
        // `cover` shows the perl and system it runs on itself
        let run = |k: &str| {
            let v = cover.runs.last().and_then(|r| r.fields.get(k));
            v.and_then(|v| v.as_ref()).map(perl_str).unwrap_or_default()
        };
        self.header(&mut p, &layout.title);
        p.print(&format!(
            r#"<body>
<h1>{title}</h1>
<table>
  <tr><td class="h" align="right">Database:</td><td align="left" colspan="4">{db}</td></tr>
  <tr><td class="h" align="right">Report Date:</td><td align="left" colspan="4">{date}</td></tr>
  <tr><td class="h" align="right">Perl Version:</td><td align="left" colspan="4">v{perl}</td></tr>
  <tr><td class="h" align="right">OS:</td><td align="left" colspan="4">{os}</td></tr>
  <tr>
    <td class="h" align="right">Thresholds:</td>
    <td class="c0">{t0}</td><td class="c1">{t1}</td><td class="c2">{t2}</td><td class="c3">{from}</td>
  </tr>
</table>
<div><br/></div>
<table>
"#,
            title = layout.title,
            db = self.o.db,
            date = self.o.date,
            perl = run("perl").trim_start_matches('v'),
            os = run("OS"),
            t0 = below(c0),
            t1 = below(c1),
            t2 = below(c2),
        ));
        let mut heads = vec!["file"];
        heads.extend(&self.heads);
        heads.push("total");
        head_row(&mut p, &heads, None);
        let files = self.o.files.iter().map(String::as_str);
        for file in files
            .filter(|f| self.summary.contains_key(*f))
            .chain(["Total"])
        {
            p.print(&match self.link(file, "", None) {
                Some(l) => format!(r#"<tr><td align="left"><a href="{l}">{file}</a></td>"#),
                None => format!(r#"<tr><td align="left">{file}</td>"#),
            });
            for c in self.show.iter().copied().chain(["total"]) {
                let Some(n) = self.counts(file, c) else {
                    p.print("<td>n/a</td>");
                    continue;
                };
                let pct = chopped(n.percentage.map_or(0.0, |p| p.as_f64()));
                if c == "time" {
                    p.print(&format!("<td>{pct}</td>"));
                    continue;
                }
                let class =
                    self.pclass(pct.trim().parse().unwrap_or(0.0), n.error.unwrap_or(0) != 0);
                let title = format!("{c}: {} / {}", n.covered.unwrap_or(0), n.total.unwrap_or(0));
                let link = has_page(c).then(|| self.link(file, c, None)).flatten();
                p.print(&match link {
                    Some(l) => {
                        format!(
                            r#"<td class="{class}" title="{title}"><a href="{l}">{pct}</a></td>"#
                        )
                    }
                    None => format!(r#"<td class="{class}" title="{title}">{pct}</td>"#),
                });
            }
            p.print("</tr>\n");
        }
        p.print(END);
        p.0
    }
}

const END: &str = "</table>\n</body>\n</html>\n";

fn has_page(criterion: &str) -> bool {
    matches!(criterion, "branch" | "condition" | "subroutine")
}

fn anchor(n: usize, line: i64) -> String {
    if n > 0 {
        String::new()
    } else {
        format!(r#"<a id="L{line}">{line}</a>"#)
    }
}

fn head_row(p: &mut Page, heads: &[&str], wide: Option<&str>) {
    p.print("<tr>");
    for h in heads {
        p.print(&if wide == Some(*h) {
            format!(r#"<th colspan="2">{h}</th>"#)
        } else {
            format!("<th>{h}</th>")
        });
    }
    p.print("</tr>\n");
}

/// Write the report; returns the path of its main page.
pub fn write(cover: &Cover, summary: &Summary, o: &Options) -> Result<std::path::PathBuf> {
    let shown = |c: &str| o.show.iter().any(|s| s == c);
    let (show, heads): (Vec<_>, Vec<_>) = CRITERIA
        .iter()
        .copied()
        .zip(CRITERIA_SHORT)
        .filter(|(c, _)| shown(c))
        .unzip();
    let ctx = Ctx {
        o,
        pages: o
            .files
            .iter()
            .map(|f| (f.as_str(), page_name(f, cover.names)))
            .collect(),
        names: cover.names,
        show,
        heads,
        summary,
    };
    let put = |name: &str, body: &[u8]| {
        let path = o.outputdir.join(name);
        fs::write(&path, body).with_context(|| format!("writing {}", path.display()))
    };
    put("cover.css", CSS.as_bytes())?;
    o.files.par_iter().try_for_each(|file| -> Result<()> {
        let Some(fc) = cover.files.get(file) else {
            return Ok(());
        };
        let page = &ctx.pages[file.as_str()];
        if let Some(body) = ctx.file_page(file, fc)? {
            put(&format!("{page}.html"), &body)?;
        }
        if o.layout.unified {
            return Ok(());
        }
        if let Some(d) = fc.branch.as_ref().filter(|_| shown("branch")) {
            put(&format!("{page}--branch.html"), &ctx.branch_page(file, d))?;
        }
        if let Some(d) = fc.condition.as_ref().filter(|_| shown("condition")) {
            put(
                &format!("{page}--condition.html"),
                &ctx.condition_page(file, d),
            )?;
        }
        if let Some(d) = fc.subroutine.as_ref().filter(|_| shown("subroutine")) {
            put(
                &format!("{page}--subroutine.html"),
                &ctx.subroutine_page(file, d),
            )?;
        }
        Ok(())
    })?;
    put(&o.layout.outputfile, &ctx.summary_page(cover))?;
    Ok(o.outputdir.join(&o.layout.outputfile))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_like_html_minimal() {
        let e = |s: &str| escape(s.chars());
        assert_eq!(
            e("if ($a < 1 && 'x') {\n"),
            "if ($a &lt; 1 &amp;&amp; &#39;x&#39;) {"
        );
        assert_eq!(e("\tx\ty"), "&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;x&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;y");
        assert_eq!(
            e("\u{e9}\u{1}\u{20ac}\u{263a}"),
            "&eacute;&#1;&euro;&#x263A;"
        );
        assert_eq!(e("a b  c\n\nd\n\n"), "a b&nbsp;&nbsp;c\n\nd");
    }

    #[test]
    fn page_names() {
        assert_eq!(page_name("lib/A-b.pm", Names::Text), "lib-A-b-pm");
        assert_eq!(page_name("\u{e9}/x", Names::Text), "\u{e9}-x");
        assert_eq!(page_name("\u{e9}/x", Names::Bytes), "--x");
    }
}
