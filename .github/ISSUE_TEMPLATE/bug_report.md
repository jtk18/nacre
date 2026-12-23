---
name: Bug report
about: nacre's output differs from cover's, or something else is wrong
---

**What happened**

<!-- For a difference from `cover`: the command you ran with each, and what
differs (a summary line, a cover.json snippet). If you can share the
database, or a small test that reproduces it, even better. -->

**Versions**

```
nacre --version
perl -v | sed -n 2p
perl -MDevel::Cover::DB -e 'print "Devel::Cover $Devel::Cover::DB::VERSION\n"'
perl -e 'require JSON::MaybeXS; print JSON::MaybeXS::JSON(), "\n"'
```

<!-- paste the output here -->

**nacre compare** (optional)

<!-- If the problem shows up on your suite, `nacre compare --out DIR` writes
DIR/report.md with numbers only (no file or test names): attach it. -->
