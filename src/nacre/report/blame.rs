//! `cover -annotation git`: who last changed each line, and when.
//!
//! Devel::Cover::Annotation::Git reads `git blame --porcelain`, which gives a
//! commit's author only the first time the commit appears, so later lines get
//! the author of whichever commit was new most recently; and a slip in a
//! regex leaves its version column empty. nacre reads `--line-porcelain`,
//! which repeats the details, and fills in the version.

use std::path::Path;
use std::process::{Command, Stdio};

use crate::perlfmt::localtime;

/// Column headings and widths, as Devel::Cover's.
pub const COLUMNS: [(&str, usize); 3] = [("version", 8), ("author", 16), ("date", 24)];

/// One line's version, author and date. Characters stand for bytes, as in
/// Perl when it reads git's output.
pub type Line = [String; 3];

/// Blame for `path`, or nothing (with a warning) when git can't say.
/// `$DEVEL_COVER_GIT_ANNOTATE` holds extra options, as for Devel::Cover.
pub fn blame(base: &Path, path: &Path, name: &str) -> Vec<Line> {
    let extra = std::env::var("DEVEL_COVER_GIT_ANNOTATE").unwrap_or_default();
    let out = Command::new("git")
        .current_dir(base)
        .arg("blame")
        .args(extra.split_whitespace())
        .args(["--line-porcelain", "--"])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output();
    match out {
        Ok(o) => {
            if !o.status.success() {
                eprintln!("nacre: no git annotation for {name}: git blame failed");
            }
            parse(&o.stdout)
        }
        Err(e) => {
            eprintln!("nacre: no git annotation for {name}: can't run git: {e}");
            Vec::new()
        }
    }
}

fn parse(porcelain: &[u8]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut now = Line::default();
    let mut first = true;
    for l in porcelain.split(|&b| b == b'\n') {
        let text = |b: &[u8]| b.iter().map(|&b| b as char).collect::<String>();
        if l.first() == Some(&b'\t') {
            lines.push(std::mem::take(&mut now));
            first = true;
        } else if first {
            now[0] = text(&l[..l.len().min(COLUMNS[0].1)]);
            first = false;
        } else if let Some(author) = l.strip_prefix(b"author ") {
            now[1] = text(author);
        } else if let Some(time) = l.strip_prefix(b"author-time ") {
            now[2] = localtime(text(time).parse().unwrap_or(0));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_has_its_own_author() {
        let blame = b"0123456789abcdef 1 1 1\nauthor Ann Other\nauthor-time 0\nsummary author x\n\
            \tfirst line\n\
            fedcba9876543210 2 2 1\nauthor Bj\xc3\xb6rn\nauthor-time 0\n\t\n\
            0123456789abcdef 3 3 1\nauthor Ann Other\nauthor-time 0\n\tauthor Not Me\n";
        let l = parse(blame);
        assert_eq!(l.len(), 3);
        assert_eq!((&*l[0][0], &*l[0][1]), ("01234567", "Ann Other"));
        assert_eq!((&*l[1][0], &*l[1][1]), ("fedcba98", "Bj\u{c3}\u{b6}rn"));
        assert_eq!((&*l[2][0], &*l[2][1]), ("01234567", "Ann Other"));
        assert_eq!(l[0][2].len(), 24);
    }
}
