//! Which files a report covers: `cover`'s `set_files`, including the
//! csh-style `glob` it uses for `-select` and `-ignore`.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result};
use regex::Regex;

use crate::cover::model::Cover;

#[derive(Debug, Clone, Default)]
pub struct FileFilter {
    /// `-select` globs
    pub select: Vec<String>,
    /// `-ignore` globs
    pub ignore: Vec<String>,
    /// `-select_re` regexes
    pub select_re: Vec<String>,
    /// `-ignore_re` regexes
    pub ignore_re: Vec<String>,
}

impl FileFilter {
    /// `set_files`: the sorted files to report on. Globs are expanded
    /// relative to `base` (the current directory for `cover`). An empty
    /// result is meaningful: `cover` then summarises every file in the table
    /// but lists none in the text report.
    pub fn files(&self, cover: &Cover, base: &Path) -> Result<Vec<String>> {
        let compile = |v: &[String]| -> Result<Vec<Regex>> {
            v.iter()
                .map(|r| Regex::new(r).with_context(|| format!("bad regex {r:?}")))
                .collect()
        };
        let select_re = compile(&self.select_re)?;
        let ignore_re = compile(&self.ignore_re)?;

        let mut f: BTreeSet<String> = if self.select.is_empty() {
            cover.files.keys().cloned().collect()
        } else {
            self.select.iter().flat_map(|p| glob(p, base)).collect()
        };
        for p in &self.ignore {
            for g in glob(p, base) {
                f.remove(&g);
            }
        }
        Ok(f.into_iter()
            .filter(|f| {
                if !cover.files.contains_key(f) {
                    return false;
                }
                if ignore_re.iter().any(|r| r.is_match(f)) {
                    return false;
                }
                if select_re.iter().any(|r| r.is_match(f)) {
                    return true;
                }
                select_re.is_empty()
            })
            .collect())
    }
}

/// Perl's `glob` (File::Glob::csh_glob): split on unquoted whitespace, then
/// bsd_glob each word with GLOB_BRACE | GLOB_NOMAGIC | GLOB_TILDE: braces
/// expand, a word without `*`, `?` or `[` comes back as-is whether or not
/// it exists, and wildcards don't match a leading `.`.
pub fn glob(pattern: &str, base: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for word in csh_words(pattern) {
        for p in expand_braces(&word) {
            let p = expand_tilde(&p);
            if !p.contains(['*', '?', '[']) {
                out.push(p);
                continue;
            }
            let mut found = walk(&p, base);
            found.sort();
            out.extend(found);
        }
    }
    out
}

fn csh_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut any = false;
    for c in s.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                any = true;
            }
            None if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            None => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn expand_tilde(p: &str) -> String {
    if p == "~" || p.starts_with("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return format!("{}{}", home.to_string_lossy(), &p[1..]);
        }
    }
    p.to_string()
}

/// csh brace expansion: `a{b,c{d,e}}f` -> abf acdf acef. `{}` is literal.
fn expand_braces(p: &str) -> Vec<String> {
    let chars: Vec<char> = p.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' && chars.get(i + 1) != Some(&'}') {
            let mut depth = 0;
            let mut parts = Vec::new();
            let mut start = i + 1;
            let mut j = i;
            while j < chars.len() {
                match chars[j] {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    ',' if depth == 1 => {
                        parts.push(chars[start..j].iter().collect::<String>());
                        start = j + 1;
                    }
                    _ => {}
                }
                j += 1;
            }
            if j >= chars.len() {
                break; // unbalanced: leave as is
            }
            parts.push(chars[start..j].iter().collect::<String>());
            let pre: String = chars[..i].iter().collect();
            let post: String = chars[j + 1..].iter().collect();
            return parts
                .iter()
                .flat_map(|m| expand_braces(&format!("{pre}{m}{post}")))
                .collect();
        }
        i += 1;
    }
    vec![p.to_string()]
}

fn walk(pattern: &str, base: &Path) -> Vec<String> {
    let absolute = pattern.starts_with('/');
    let comps: Vec<&str> = pattern.split('/').filter(|c| !c.is_empty()).collect();
    let mut paths = vec![if absolute {
        "/".to_string()
    } else {
        String::new()
    }];
    for (k, comp) in comps.iter().enumerate() {
        let last = k + 1 == comps.len();
        let mut next = Vec::new();
        for p in &paths {
            let join = |name: &str| {
                if p.is_empty() || p.ends_with('/') {
                    format!("{p}{name}")
                } else {
                    format!("{p}/{name}")
                }
            };
            if !comp.contains(['*', '?', '[']) {
                next.push(join(comp));
                continue;
            }
            let dir = if p.is_empty() {
                base.to_path_buf()
            } else if absolute {
                Path::new(p).to_path_buf()
            } else {
                base.join(p)
            };
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') && !comp.starts_with('.') {
                    continue;
                }
                if fnmatch(comp, &name) && (last || e.path().is_dir()) {
                    next.push(join(&name));
                }
            }
        }
        paths = next;
    }
    paths
        .into_iter()
        .filter(|p| {
            let full = if absolute {
                Path::new(p).to_path_buf()
            } else {
                base.join(p)
            };
            full.symlink_metadata().is_ok()
        })
        .collect()
}

/// Shell wildcard match of one path component: `*`, `?`, `[a-z]`, `[!x]`.
fn fnmatch(pat: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|i| go(&p[1..], &n[i..])),
            Some('?') => !n.is_empty() && go(&p[1..], &n[1..]),
            Some('[') => {
                let Some(&c) = n.first() else { return false };
                let mut i = 1;
                let negate = matches!(p.get(1), Some('!'));
                if negate {
                    i += 1;
                }
                let mut matched = false;
                let mut first = true;
                while i < p.len() && (first || p[i] != ']') {
                    first = false;
                    if p.get(i + 1) == Some(&'-') && p.get(i + 2).is_some_and(|&e| e != ']') {
                        if p[i] <= c && c <= p[i + 2] {
                            matched = true;
                        }
                        i += 3;
                    } else {
                        if p[i] == c {
                            matched = true;
                        }
                        i += 1;
                    }
                }
                if i >= p.len() {
                    // no closing ']': treat '[' literally
                    return c == '[' && go(&p[1..], &n[1..]);
                }
                matched != negate && go(&p[i + 1..], &n[1..])
            }
            Some('\\') if p.len() > 1 => n.first() == Some(&p[1]) && go(&p[2..], &n[1..]),
            Some(&c) => n.first() == Some(&c) && go(&p[1..], &n[1..]),
        }
    }
    let p: Vec<char> = pat.chars().collect();
    let n: Vec<char> = name.chars().collect();
    go(&p, &n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn braces_and_words() {
        assert_eq!(expand_braces("a{b,c{d,e}}f"), ["abf", "acdf", "acef"]);
        assert_eq!(expand_braces("x{}y"), ["x{}y"]);
        assert_eq!(
            csh_words("lib/a.pm  'odd dir/x'"),
            ["lib/a.pm", "odd dir/x"]
        );
    }

    #[test]
    fn wildcards() {
        assert!(fnmatch("*.pm", "Foo.pm"));
        assert!(!fnmatch("*.pm", "Foo.pl"));
        assert!(fnmatch("F[a-z]o.p?", "Foo.pm"));
        assert!(fnmatch("[!a]*", "b"));
        assert!(!fnmatch("[!a]*", "a"));
    }

    #[test]
    fn nomagic_and_walk() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("lib/A")).unwrap();
        std::fs::write(d.path().join("lib/A/x.pm"), "").unwrap();
        std::fs::write(d.path().join("lib/A/.h.pm"), "").unwrap();
        std::fs::write(d.path().join("lib/y.pm"), "").unwrap();
        assert_eq!(glob("lib/*/*.pm", d.path()), ["lib/A/x.pm"]);
        assert_eq!(glob("lib/{A/x,y}.pm", d.path()), ["lib/A/x.pm", "lib/y.pm"]);
        assert_eq!(glob("nope.pm", d.path()), ["nope.pm"]);
        assert!(glob("nope*.pm", d.path()).is_empty());
    }
}
