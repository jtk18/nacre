//! Golden tests: nacre's output for a checked-in Devel::Cover database must
//! equal what Devel::Cover's own `cover` produced for it.
//!
//! tests/golden/convoluted/cover_db was written by Devel::Cover 1.51 running
//! fixtures/convoluted's tests (minus twins.t, which records absolute paths);
//! the run metadata's absolute "dir"/"name" were rewritten. The expected
//! files were produced from fixtures/convoluted with:
//!
//!   cover -report json -outputdir OUT tests/golden/convoluted/cover_db
//!   (summary.txt: the table from stdout; cover.normalized.json:
//!    scripts/normalize-json.pl OUT/cover.json)
//!   cover -silent -nosummary -report text tests/golden/convoluted/cover_db
//!   (text.txt: stdout through scripts/normalize-stdout.pl)
//! each on a copy of the database, as `cover` rewrites it.

use std::fs;
use std::path::{Path, PathBuf};

use nacre::cover::db::{load, LoadOptions};
use nacre::cover::merge::merge_runs;
use nacre::report;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn opts(db: &Path) -> LoadOptions {
    let mut o = LoadOptions::new(db);
    o.base = root().join("fixtures/convoluted");
    o
}

/// Devel::Cover orders runs with equal start times randomly; compare them
/// in a fixed order.
fn normalized(json: &str) -> Value {
    let mut v: Value = serde_json::from_str(json).unwrap();
    if let Some(Value::Array(runs)) = v.get_mut("runs") {
        runs.sort_by(|a, b| {
            let (sa, sb) = (
                a["start"].as_f64().unwrap_or(0.0),
                b["start"].as_f64().unwrap_or(0.0),
            );
            sa.partial_cmp(&sb)
                .unwrap()
                .then_with(|| a.to_string().cmp(&b.to_string()))
        });
    }
    v
}

fn expected(name: &str) -> (Value, Vec<u8>) {
    let dir = root().join("tests/golden").join(name);
    let json = fs::read_to_string(dir.join("cover.normalized.json")).unwrap();
    (
        normalized(&json),
        fs::read(dir.join("summary.txt")).unwrap(),
    )
}

fn table_bytes(cover: &nacre::cover::model::Cover) -> Vec<u8> {
    let t = report::text_summary(
        cover,
        &report::TableOptions {
            width: 80,
            ..Default::default()
        },
    );
    let mut b = report::perl_print_bytes(t.trim_end_matches('\n'));
    b.push(b'\n');
    b
}

#[test]
fn convoluted_matches_cover() {
    let db = root().join("tests/golden/convoluted/cover_db");
    let (cover, _) = load(&opts(&db)).unwrap();
    let (want_json, want_table) = expected("convoluted");
    assert_eq!(
        String::from_utf8_lossy(&table_bytes(&cover)),
        String::from_utf8_lossy(&want_table),
        "summary table"
    );
    let got = normalized(&report::json(&cover, false, false));
    assert_eq!(got["summary"], want_json["summary"], "summary");
    assert_eq!(got, want_json, "cover.json");
}

/// Sort the text report's run blocks, as scripts/normalize-stdout.pl does
/// (forked runs share a start time and come out in random order).
fn sort_run_blocks(text: &[u8]) -> Vec<u8> {
    let mut blocks: Vec<&[u8]> = Vec::new();
    let mut rest = text;
    while rest.starts_with(b"Run:  ") {
        let end = rest
            .windows(2)
            .position(|w| w == b"\n\n")
            .map_or(rest.len(), |p| p + 2);
        blocks.push(&rest[..end]);
        rest = &rest[end..];
    }
    blocks.sort();
    let mut out = blocks.concat();
    out.extend_from_slice(rest);
    out
}

#[test]
fn convoluted_text_report_matches_cover() {
    let db = root().join("tests/golden/convoluted/cover_db");
    let (cover, _) = load(&opts(&db)).unwrap();
    let files: Vec<String> = cover.files.keys().cloned().collect();
    let show: Vec<String> = cover.collected.iter().cloned().collect();
    let base = root().join("fixtures/convoluted");
    let got = report::text::report(
        &cover,
        &report::text::TextOptions {
            files: &files,
            show: &show,
            ignore_covered_err: false,
            base: &base,
            git: false,
        },
    );
    let want = fs::read(root().join("tests/golden/convoluted/text.txt")).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&sort_run_blocks(&got)),
        String::from_utf8_lossy(&want)
    );
}

#[test]
fn convoluted_after_nacre_merge_matches_cover() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("cover_db");
    copy_dir(&root().join("tests/golden/convoluted/cover_db"), &db);
    let stats = merge_runs(&db, false).unwrap();
    assert_eq!(stats.run_dirs_removed, 19);
    assert!(
        !db.join("runs").read_dir().unwrap().any(|_| true),
        "runs/ emptied"
    );
    let (cover, _) = load(&opts(&db)).unwrap();
    let (want_json, _) = expected("convoluted");
    assert_eq!(normalized(&report::json(&cover, false, false)), want_json);
}

/// The HTML report has no counterpart in `cover` to equal, so check that it
/// agrees with the summary and hangs together: a file has gaps exactly when
/// something in it is untested, every partly tested line says why, and
/// every link leads somewhere.
#[test]
fn html_report_agrees_with_the_summary() {
    use nacre::cover::summary::{calculate, SummaryOptions};
    let db = root().join("tests/golden/convoluted/cover_db");
    let (cover, _) = load(&opts(&db)).unwrap();
    let files: Vec<String> = cover.files.keys().cloned().collect();
    let show: Vec<String> = cover
        .collected
        .iter()
        .filter(|c| *c != "pod")
        .cloned()
        .collect();
    let summary = calculate(
        &cover,
        &SummaryOptions {
            criteria: show.clone(),
            files: Some(files.clone()),
            ..Default::default()
        },
    );
    let tmp = tempfile::tempdir().unwrap();
    let index = report::html::write(
        &cover,
        &summary,
        &report::html::Options {
            outputdir: tmp.path(),
            files: &files,
            show: &show,
            ignore_covered_err: false,
            base: &root().join("fixtures/convoluted"),
            date: "2025-01-01 00:00:00",
            title: Some("A <title>"),
        },
    )
    .unwrap();
    let dir = index.parent().unwrap();
    let text = fs::read_to_string(&index).unwrap();
    assert!(text.contains("<h1>A &lt;title&gt;</h1>"));

    let row =
        regex::Regex::new(r#"<th scope="row"><a href="(files/[^"]+)">.*?data-v="(\d+)""#).unwrap();
    let mut seen = 0;
    for r in row.captures_iter(&text) {
        let page = fs::read_to_string(dir.join(&r[1])).unwrap();
        let gaps = page.contains("<div class=\"l m") || page.contains("<div class=\"l p");
        assert_eq!(gaps, &r[2] != "0", "{}", &r[1]);
        for (i, l) in page.lines().enumerate() {
            if l.starts_with("<div class=\"l p") {
                let next = page.lines().nth(i + 1).unwrap();
                assert!(next.starts_with("<div class=\"w p\">"), "{}: {l}", &r[1]);
            }
        }
        seen += 1;
    }
    assert_eq!(seen, files.len());

    let link = regex::Regex::new(r##"href="([^"#]*)(?:#([^"]+))?""##).unwrap();
    let mut pages: Vec<PathBuf> = fs::read_dir(dir.join("files"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    pages.push(index.clone());
    for p in &pages {
        let text = fs::read_to_string(p).unwrap();
        for l in link.captures_iter(&text) {
            if l[1].starts_with("https:") {
                continue;
            }
            let to = if l[1].is_empty() {
                p.clone()
            } else {
                p.parent().unwrap().join(&l[1])
            };
            let target = fs::read_to_string(&to).unwrap_or_else(|_| panic!("{p:?}: {}", &l[0]));
            if let Some(id) = l.get(2) {
                let id = format!("id=\"{}\"", id.as_str());
                assert!(target.contains(&id), "{p:?}: {}", &l[0]);
            }
        }
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

/// `nacre test` starts by deleting the old database: only ever a database.
#[test]
fn test_deletes_nothing_but_a_database() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("precious.txt"), "x").unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nacre"))
        .current_dir(dir.path())
        .args(["test", "--db", "."])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(dir.path().join("precious.txt").exists());
}
