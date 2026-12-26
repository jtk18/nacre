//! What `nacre test` and `nacre compare` do when things go wrong. Without
//! coverage, so that perl is all these need.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn dist(tests: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for d in ["t", "tmp"] {
        fs::create_dir(dir.path().join(d)).unwrap();
    }
    for (name, src) in tests {
        fs::write(dir.path().join("t").join(name), src).unwrap();
    }
    dir
}

fn nacre(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_nacre"));
    c.current_dir(dir)
        .env("TMPDIR", dir.join("tmp"))
        .args(args)
        .stdin(Stdio::null());
    c
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn compare_replaces_nothing_but_its_own_output() {
    let dir = dist(&[("a.t", "print qq{1..1\\nok 1\\n}")]);
    let precious = dir.path().join("out/precious.txt");
    fs::create_dir(dir.path().join("out")).unwrap();
    fs::write(&precious, "x").unwrap();
    // names it uses itself prove nothing without its marker
    fs::create_dir_all(dir.path().join("mine/report")).unwrap();
    fs::write(dir.path().join("mine/report/x"), "x").unwrap();
    for out in [".", "..", "out", "mine", "t"] {
        let o = nacre(dir.path(), &["compare", "--force", "--out", out])
            .output()
            .unwrap();
        assert!(!o.status.success(), "{out}");
        assert!(text(&o).contains("won't replace"), "{out}: {}", text(&o));
    }
    assert!(precious.exists());
    assert!(dir.path().join("mine/report/x").exists());
    assert!(dir.path().join("t/a.t").exists());
}

/// Verdicts that need the process, not just its output: the same alone and
/// in a batch.
#[test]
fn end_blocks_decide_the_exit_code() {
    let tap = "print qq{1..1\\nok 1\\n};";
    let tests = [
        ("ok.t", format!("{tap} END {{ $? = 0 }}"), true),
        ("saved.t", format!("{tap} exit 5; END {{ $? = 0 }}"), true),
        ("status.t", format!("{tap} END {{ $? = 3 }}"), false),
        ("exit.t", format!("{tap} END {{ exit 4 }}"), false),
        ("die.t", format!("{tap} END {{ die 'x' }}"), false),
        (
            "sees.t",
            format!("{tap} exit 5; END {{ $? = 0 if $? == 5 }}"),
            true,
        ),
    ];
    let files: Vec<(&str, &str)> = tests.iter().map(|t| (t.0, t.1.as_str())).collect();
    let dir = dist(&files);
    for batch in [
        &["--batch", "1"][..],
        &["--batch", "20", "--no-retry", "-j1"],
    ] {
        let o = nacre(dir.path(), &["test", "--no-cover"])
            .args(batch)
            .output()
            .unwrap();
        let out = text(&o);
        for (name, _, ok) in &tests {
            let line = out.lines().find(|l| l.starts_with(&format!("t/{name} ")));
            let line = line.unwrap_or_else(|| panic!("no {name} in {out}"));
            assert_eq!(line.contains(".. ok "), *ok, "{batch:?}: {line}");
        }
    }
}

/// A daemon in a session of its own keeps the test's output open.
#[test]
fn a_daemon_does_not_outlast_the_timeout() {
    let dir = dist(&[(
        "d.t",
        "use POSIX; $| = 1; print qq{1..1\\nok 1\\n};
         if (!fork) { POSIX::setsid(); sleep 30; POSIX::_exit(0) }",
    )]);
    let start = Instant::now();
    let o = nacre(dir.path(), &["test", "--no-cover", "--timeout", "1"])
        .output()
        .unwrap();
    assert!(start.elapsed() < Duration::from_secs(20));
    assert!(o.status.success(), "{}", text(&o));
}

#[test]
fn a_signal_stops_the_tests_too() {
    let dir = dist(&[(
        "s.t",
        "open my $f, '>', 'pid.tmp'; print $f $$; close $f; rename 'pid.tmp', 'pid'; sleep 60;",
    )]);
    let mut cmd = nacre(dir.path(), &["test", "--no-cover"]);
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: resets a handler this test run may have been started without
    unsafe {
        cmd.pre_exec(|| {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut child = cmd.spawn().unwrap();
    let pid = dir.path().join("pid");
    let start = Instant::now();
    while !pid.exists() {
        assert!(start.elapsed() < Duration::from_secs(30), "never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    let test: i32 = fs::read_to_string(&pid).unwrap().parse().unwrap();
    // SAFETY: plain signals to processes this test started.
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    let status = child.wait().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGINT));
    assert_ne!(unsafe { libc::kill(test, 0) }, 0, "the test still runs");
    let left = fs::read_dir(dir.path().join("tmp")).unwrap().count();
    assert_eq!(left, 0, "temporary directories left behind");
}

/// Others can write to /tmp: nothing there may have a name they can guess,
/// or be open to them.
#[test]
fn temporary_directories_are_private() {
    let dir = dist(&[(
        "p.t",
        "my @d = grep -d, glob(($ENV{TMPDIR} =~ s{/nacre-job.*}{}r) . '/nacre-*');
         open my $f, '>', 'seen'; printf $f qq{%s %o\\n}, $_, (stat)[2] & 07777 for @d;
         print qq{1..1\\nok 1\\n};",
    )]);
    let child = nacre(dir.path(), &["test", "--no-cover", "--tmpdir-per-job"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id().to_string();
    assert!(child.wait_with_output().unwrap().status.success());
    let seen = fs::read_to_string(dir.path().join("seen")).unwrap();
    assert_eq!(seen.lines().count(), 2, "{seen}");
    for l in seen.lines() {
        assert!(l.ends_with(" 700"), "{l}");
        assert!(!l.contains(&pid), "{l}");
    }
}

/// `cover` dies on a structure it can't read. Leaving the file out without a
/// word would raise the total.
#[test]
fn a_damaged_structure_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("cover_db");
    fs::create_dir_all(db.join("runs/1")).unwrap();
    fs::create_dir_all(db.join("structure")).unwrap();
    fs::write(dir.path().join("A.pm"), "1;\n").unwrap();
    // md5 of "1;\n"
    let digest = Command::new("perl")
        .args(["-MDigest::MD5=md5_hex", "-e", "print md5_hex(qq{1;\\n})"])
        .output()
        .unwrap();
    let digest = String::from_utf8(digest.stdout).unwrap();
    let run = serde_json::json!({"runs": {"1": {
        "collected": ["statement"], "digests": {"A.pm": digest},
        "count": {"A.pm": {"statement": [1]}}, "start": 1.0, "finish": 2.0,
    }}});
    fs::write(db.join("runs/1/cover.14"), run.to_string()).unwrap();
    let st = db.join("structure").join(&digest);
    let good = serde_json::json!({"file": "A.pm", "digest": digest, "statement": [1]}).to_string();
    let report = || nacre(dir.path(), &["report"]).output().unwrap();

    fs::write(&st, &good).unwrap();
    let o = report();
    assert!(o.status.success(), "{}", text(&o));
    fs::write(&st, &good[..good.len() / 2]).unwrap();
    let o = report();
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains(&digest));

    // a source that changed is left out, and that is said
    fs::write(&st, &good).unwrap();
    fs::write(dir.path().join("A.pm"), "2;\n").unwrap();
    let o = report();
    assert!(String::from_utf8_lossy(&o.stderr).contains("A.pm has changed"));

    let mode = fs::metadata(&st).unwrap().permissions().mode();
    assert_ne!(mode & 0o400, 0, "a report changes nothing in the database");
}

/// What is needed to see why a test failed, without asking for it.
#[test]
fn failures_say_why() {
    let dir = dist(&[
        ("a.t", "print qq{1..2\\nok 1 - fine\\nnot ok 2 - bad\\n}; print STDERR qq{# got: 3\\n}; exit 1"),
        ("d.t", "print qq{ok 1 - fine\\n}; die qq{gone wrong\\n}"),
    ]);
    for batch in ["1", "20"] {
        let o = nacre(dir.path(), &["test", "--no-cover", "--batch", batch])
            .output()
            .unwrap();
        let out = text(&o);
        for want in ["not ok 2 - bad", "# got: 3", "gone wrong"] {
            assert!(out.contains(want), "{want}: {out}");
        }
        assert!(!out.contains("ok 1 - fine"), "{out}");
    }
}

/// Perl ignores $PERL5LIB under -T; prove passes it on.
#[test]
fn taint_tests_find_their_modules() {
    let dir = dist(&[(
        "t.t",
        "#!perl -wT\nuse Elsewhere; print qq{1..1\\n}, ${^TAINT} ? '' : 'not ', qq{ok 1\\n};",
    )]);
    let lib = dir.path().join("elsewhere");
    fs::create_dir(&lib).unwrap();
    fs::write(lib.join("Elsewhere.pm"), "package Elsewhere; 1;").unwrap();
    let o = nacre(dir.path(), &["test", "--no-cover"])
        .env("PERL5LIB", &lib)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", text(&o));
}

/// Tests in a batch must not miss what a module sets up when it is loaded:
/// it stays loaded, so only the first test would have it. The worst case is
/// a test library that chooses the database.
#[test]
fn a_batch_keeps_what_modules_set_up() {
    let env = "use lib '.'; use TestEnv; use App;
        print qq{1..1\\n}, App::db() eq 'test' ? '' : 'not ', qq{ok 1\\n};";
    let warns = "use lib '.'; use Strict; my $x = 1; print qq{1..1\\nok 1\\n};";
    let bad = format!("{warns} warn 'oops';");
    let dir = dist(&[
        ("e1.t", env),
        ("e2.t", &format!("local $ENV{{APP_DB}} = 'test'; {env}")),
        ("e3.t", env),
        ("w1.t", warns),
        ("w2.t", &bad),
        ("w3.t", warns),
        ("w4.t", &bad),
    ]);
    for (name, src) in [
        ("TestEnv.pm", "package TestEnv; $ENV{APP_DB} = 'test'; 1;"),
        (
            "App.pm",
            "package App; sub db { $ENV{APP_DB} // 'live' } 1;",
        ),
        // a handler, and a verdict given in an END block
        (
            "Strict.pm",
            "package Strict; my $n = 0; $SIG{__WARN__} = sub { $n++ }; END { $? = 1 if $n } 1;",
        ),
    ] {
        fs::write(dir.path().join(name), src).unwrap();
    }
    for batch in ["1", "20"] {
        let o = nacre(dir.path(), &["test", "--no-cover", "-j1", "--batch", batch])
            .output()
            .unwrap();
        let out = text(&o);
        for (name, ok) in [
            ("e1", true),
            ("e2", true),
            ("e3", true),
            ("w1", true),
            ("w2", false),
            ("w3", true),
            ("w4", false),
        ] {
            let line = out
                .lines()
                .find(|l| l.starts_with(&format!("t/{name}.t ")))
                .unwrap();
            assert_eq!(line.contains(".. ok "), ok, "--batch {batch}: {out}");
            assert!(!line.contains("in a batch"), "--batch {batch}: {out}");
        }
    }
}

/// What a module sets for the script that uses it is not true of the next
/// one: Mojolicious::Lite keeps the script's name in $ENV{MOJO_EXE}, and
/// looks for its configuration beside it.
#[test]
fn a_batch_forgets_which_test_it_was() {
    let test = "use lib '.'; use Lite;
        print qq{1..1\n}, $ENV{LITE_EXE} eq __FILE__ ? '' : 'not ', qq{ok 1\n};";
    let dir = dist(&[("a.t", test), ("b.t", test), ("c.t", test)]);
    fs::write(
        dir.path().join("Lite.pm"),
        "package Lite; sub import { $ENV{LITE_EXE} ||= (caller)[1] } 1;",
    )
    .unwrap();
    let o = nacre(dir.path(), &["test", "--no-cover", "-j1", "--batch", "20"])
        .output()
        .unwrap();
    let out = text(&o);
    assert!(o.status.success() && !out.contains("in a batch"), "{out}");
}

/// A module's END block that fails the process fails a test of the batch.
#[test]
fn a_batch_that_exits_with_an_error_is_not_ok() {
    let quiet = "use lib '.'; use Guard; print qq{1..1\\nok 1\\n};";
    let dir = dist(&[
        ("a.t", quiet),
        ("b.t", &format!("{quiet} $Guard::open++;")),
        ("c.t", quiet),
    ]);
    fs::write(
        dir.path().join("Guard.pm"),
        "package Guard; END { $? = 1 if $Guard::open } 1;",
    )
    .unwrap();
    for args in [&[][..], &["--no-retry"][..]] {
        let o = nacre(dir.path(), &["test", "--no-cover", "-j1", "--batch", "20"])
            .args(args)
            .output()
            .unwrap();
        let out = text(&o);
        assert!(!o.status.success());
        assert!(out.contains("failed: t/b.t"), "{out}");
        // run again on their own, the others are fine
        assert!(!args.is_empty() || out.contains(" 1 failed;"), "{out}");
    }
}

/// Only the database goes, whatever else is in its directory.
#[test]
fn deleting_a_database_leaves_other_files() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("artifacts");
    let make = || {
        fs::create_dir_all(db.join("runs/1")).unwrap();
        fs::write(db.join("runs/1/cover.14"), r#"{"runs":{}}"#).unwrap();
        fs::write(db.join("digests"), "{}").unwrap();
        fs::write(db.join("cover.json"), "{}").unwrap();
    };
    make();
    let run = || {
        nacre(dir.path(), &["delete", "artifacts"])
            .output()
            .unwrap()
    };
    assert!(run().status.success());
    assert!(!db.exists());

    make();
    for d in [".git", "html"] {
        fs::create_dir(db.join(d)).unwrap();
        fs::write(db.join(d).join("x"), "x").unwrap();
    }
    fs::write(db.join("notes.html"), "<p>mine").unwrap();
    let o = run();
    assert!(text(&o).contains("3 other files"), "{}", text(&o));
    let mut left: Vec<_> = fs::read_dir(&db)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, [".git", "html", "notes.html"]);
    assert!(db.join(".git/x").exists() && db.join("html/x").exists());
}

/// nacre's own HTML report goes with the database, and one that is left by
/// itself (the run after it never began) doesn't stop the next run.
#[test]
fn an_html_report_is_deleted_with_its_database() {
    let dir = dist(&[]);
    let db = dir.path().join("cover_db");
    let make = || {
        fs::create_dir_all(db.join("runs/1")).unwrap();
        fs::write(db.join("runs/1/cover.14"), r#"{"runs":{}}"#).unwrap();
        let o = nacre(dir.path(), &["report", "--report", "html"])
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", text(&o));
        assert!(db.join("html/index.html").exists());
    };
    for alone in [false, true] {
        make();
        if alone {
            fs::remove_dir_all(db.join("runs")).unwrap();
        }
        let o = nacre(dir.path(), &["delete"]).output().unwrap();
        assert!(o.status.success(), "{}", text(&o));
        assert!(!db.exists(), "{}", text(&o));
    }
}

/// As with prove: a script that a test runs finds the distribution's modules,
/// before those of $PERL5LIB.
#[test]
fn perls_that_tests_start_get_the_library_directories() {
    let src = "my $o = `$^X -e 'use Mine; print Mine::x(), q{ }, Theirs->can(q{x}) ? 1 : 0' 2>&1`;
        print qq{1..1\n}, $o eq 'ours 0' ? '' : 'not ', qq{ok 1 - $o\n};";
    let names = ["a.t", "b.t", "c.t", "d.t", "e.t", "f.t", "g.t", "h.t"];
    let dir = dist(&names.map(|n| (n, src)));
    for (d, says) in [("lib", "ours"), ("other", "theirs")] {
        fs::create_dir(dir.path().join(d)).unwrap();
        let m = format!("package Mine; sub x {{ '{says}' }} 1");
        fs::write(dir.path().join(d).join("Mine.pm"), m).unwrap();
    }
    for args in [
        &["test", "--no-cover", "-l"][..],
        &["test", "--no-cover", "-I", "lib"],
        &["test", "--no-cover", "-l", "-j1", "--batch", "20"],
    ] {
        let o = nacre(dir.path(), args)
            .env("PERL5LIB", dir.path().join("other"))
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}: {}", text(&o));
    }
}

/// --write-isolation may name the file --isolation reads.
#[test]
fn an_isolation_list_is_added_to() {
    let ok = "print qq{1..1\\nok 1\\n};";
    let after_a = "print qq{1..1\\n}, $Seen::a ? 'not ' : '', qq{ok 1\\n};";
    let a = format!("$Seen::a = 1; {ok}");
    // enough of them for a and b to share a process
    let mut tests = vec![("a.t", a.as_str()), ("b.t", after_a)];
    tests.extend(["c.t", "d.t", "e.t", "f.t", "g.t", "h.t"].map(|t| (t, ok)));
    let dir = dist(&tests);
    let list = dir.path().join("list");
    fs::write(&list, "# by hand\nserial t/db/**").unwrap();
    for _ in 0..2 {
        let o = nacre(dir.path(), &["test", "--no-cover", "-j1", "--batch", "20"])
            .args(["--isolation", "list", "--write-isolation", "list"])
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(
            fs::read_to_string(&list).unwrap(),
            "# by hand\nserial t/db/**\nalone t/b.t\n"
        );
    }
}

/// As near to Devel::Cover as is needed to get past the first check.
fn pretend_devel_cover(dir: &Path, db: &str) -> std::path::PathBuf {
    let inc = dir.join("inc");
    for (name, src) in [
        ("Devel/Cover.pm", "package Devel::Cover; sub import {} 1;"),
        ("Devel/Cover/DB.pm", db),
        ("JSON/MaybeXS.pm", "package JSON::MaybeXS; 1;"),
    ] {
        let file = inc.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, src).unwrap();
    }
    inc
}

const OK: &str = "print qq{1..1\\nok 1\\n}";

/// One message that says what is wrong, before anything is run or deleted.
#[test]
fn what_cannot_work_is_said_first() {
    let dir = dist(&[("a.t", OK)]);
    let inc = pretend_devel_cover(
        dir.path(),
        "die qq{Can't locate Devel/Cover/DB.pm in \\@INC\\n}",
    );
    fs::create_dir_all(dir.path().join("empty")).unwrap();
    fs::create_dir_all(dir.path().join("cover_db/runs/1")).unwrap();
    fs::write(dir.path().join("cover_db/runs/1/cover.14"), "{}").unwrap();
    for (args, want) in [
        (&["test"][..], "can't find Devel::Cover"),
        (&["test", "--perl", "/no/perl"], "/no/perl"),
        (&["test", "--no-cover", "--perl", "/no/perl"], "/no/perl"),
        (&["test", "t/a.t", "t/typo.t"], "directory: t/typo.t"),
        (&["test", "empty"], "no *.t files in empty"),
        (&["test", "--skip", "t/*"], "--skip leaves out all 1"),
        (&["compare", "--out", "new"], "can't find Devel::Cover"),
    ] {
        let o = nacre(dir.path(), args)
            .env("PERL5LIB", &inc)
            .output()
            .unwrap();
        let out = text(&o);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {out}");
        assert!(out.contains(want), "{args:?}: {out}");
        assert_eq!(out.trim_end().lines().count(), 1, "{args:?}: {out}");
        assert!(dir.path().join("cover_db/runs/1/cover.14").exists());
    }
    let o = nacre(&dir.path().join("empty"), &["test"])
        .output()
        .unwrap();
    assert!(text(&o).contains("there is no t directory"), "{}", text(&o));
}

#[test]
fn skipped_and_killed_tests_say_so() {
    let dir = dist(&[
        ("a.t", OK),
        ("k.t", "print qq{ok 1\\n}; kill 9, $$; sleep 9"),
        ("s.t", "print qq{1..0 # SKIP no network\\n}"),
    ]);
    for batch in ["1", "20"] {
        let o = nacre(dir.path(), &["test", "--no-cover", "-j1", "--batch", batch])
            .output()
            .unwrap();
        let out = text(&o);
        for want in [
            ".. FAILED (killed by SIGKILL) ",
            ".. skipped: no network ",
            "3 test files, 1 failed, 1 skipped;",
        ] {
            assert!(out.contains(want), "--batch {batch}: {want}: {out}");
        }
        assert!(!out.contains("Some(") && !out.contains("None"), "{out}");
    }
}

/// Devel::Cover would rather test blib/.
#[test]
fn an_old_blib_gets_a_warning() {
    let dir = dist(&[("a.t", OK)]);
    let inc = pretend_devel_cover(dir.path(), "package Devel::Cover::DB; 1;");
    for d in ["lib", "blib/lib"] {
        fs::create_dir_all(dir.path().join(d).join("My")).unwrap();
        fs::write(dir.path().join(d).join("My/App.pm"), "1;").unwrap();
    }
    let warned = |args: &[&str]| {
        let o = nacre(dir.path(), &["test", "--no-accel"])
            .args(args)
            .env("PERL5LIB", &inc)
            .output()
            .unwrap();
        text(&o).contains("lib/My/App.pm has changed since it was built")
    };
    assert!(!warned(&["-l"]));
    fs::write(dir.path().join("lib/My/App.pm"), "2;").unwrap();
    assert!(warned(&["-l"]));
    assert!(warned(&[]));
    assert!(!warned(&["-b"]));
    assert!(!warned(&["-l", "--no-cover"]));
    assert!(!warned(&["-l", "--cover-options=-blib,0"]));
}

/// `nacre test | head`: no complaints, and no tests left running.
#[test]
fn when_nobody_reads_the_output_it_stops() {
    use std::io::{BufRead, BufReader, Read};
    let slow =
        "open my $f, '>', 'pid.tmp'; print $f $$; close $f; rename 'pid.tmp', 'pid'; sleep 60;";
    let wait = "select undef, undef, undef, .05 until -e 'pid'; print qq{1..1\\nok 1\\n}";
    // a second line, once the first has been read and the pipe closed
    let late = wait.replace("pid", "closed");
    let dir = dist(&[("a.t", wait), ("b.t", &late), ("s.t", slow)]);
    let mut child = nacre(dir.path(), &["test", "--no-cover", "-j3"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert!(line.starts_with("t/a.t "), "{line}");
    drop(out);
    fs::write(dir.path().join("closed"), "").unwrap();
    let start = Instant::now();
    let status = child.wait().unwrap();
    assert!(start.elapsed() < Duration::from_secs(20));
    assert_eq!(status.signal(), Some(libc::SIGPIPE));
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert_eq!(err, "");
    let test: i32 = fs::read_to_string(dir.path().join("pid"))
        .unwrap()
        .parse()
        .unwrap();
    // SAFETY: signal 0 only asks whether the process is there.
    assert_ne!(unsafe { libc::kill(test, 0) }, 0, "the test still runs");
}

/// `cover` ignores a filter that leaves nothing, so nacre does, but says so.
#[test]
fn a_filter_that_leaves_nothing_is_pointed_out() {
    let dir = dist(&[]);
    let db = dir.path().join("cover_db");
    fs::create_dir_all(db.join("runs/1")).unwrap();
    fs::create_dir_all(db.join("structure")).unwrap();
    fs::write(dir.path().join("A.pm"), "1;\n").unwrap();
    let md5 = "print Digest::MD5->new->addfile(*STDIN)->hexdigest";
    let digest = Command::new("perl")
        .args(["-MDigest::MD5", "-e", md5])
        .stdin(fs::File::open(dir.path().join("A.pm")).unwrap())
        .output()
        .unwrap();
    let digest = String::from_utf8(digest.stdout).unwrap();
    let run = serde_json::json!({"runs": {"1": {
        "collected": ["statement"], "digests": {"A.pm": digest},
        "count": {"A.pm": {"statement": [1]}}, "start": 1.0, "finish": 2.0,
    }}});
    fs::write(db.join("runs/1/cover.14"), run.to_string()).unwrap();
    let st = serde_json::json!({"file": "A.pm", "digest": digest, "statement": [1]});
    fs::write(db.join("structure").join(&digest), st.to_string()).unwrap();
    for (args, warns) in [
        (&["report"][..], false),
        (&["report", "--select-re", "^A"], false),
        (&["report", "--select-re", "^B"], true),
        (&["report", "--select", "B.pm"], true),
        (&["cover", "-ignore_re", "A", "-report", "text"], true),
    ] {
        let o = nacre(dir.path(), args).output().unwrap();
        assert!(o.status.success(), "{}", text(&o));
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(err.contains("leave no file"), warns, "{args:?}: {err}");
    }
}
