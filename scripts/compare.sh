#!/usr/bin/env bash
# Differential test of nacre against Devel::Cover's `cover`.
#
#   scripts/compare.sh <source dir> <pristine cover_db> [work dir]
#
# Runs `cover ARGS` and `nacre cover ARGS` (nacre's mode that takes cover's
# option syntax) on separate copies of the database, from <source dir> since
# database paths are relative to where the tests ran, and requires:
#   * cover.json byte-identical (-report json)
#   * stdout identical: progress messages and summary table, with each
#     tool's work directory normalised
#   * the same for -report text (the per-line listing)
#   * every page of -report html identical, apart from the comment saying
#     what wrote it, the report date and the stylesheet (scripts/same-html.pl)
#   * -report compilation to print the same lines 
#     (scripts/same-compilation.pl says what is ignored)
#   * coverage.vim and coverage.lua the same (-report vim and nvim), when the
#     Template module `cover` needs for them is installed
#     (scripts/same-editor.pl says what is ignored)
#   * sonar_generic.xml byte-identical (-report SonarGeneric), when
#     Devel::Cover::Report::SonarGeneric is installed (its fixed output path
#     is redirected with perl/lib/Devel/Nacre/SonarOut.pm). Where it dies on
#     a file with no statement data, nacre leaves the file out instead, and
#     the comparison is with SonarGeneric run with those files -ignore_re'd.
#   * `-write DIR` to write the same database (JSON only), and `cover` to
#     report the same on what `-write` leaves in place of the first database
#   * nacre on the database `cover` just merged (cover.14 instead of runs/)
#     to give the same cover.json again, and `cover` on one nacre merged
# Where Devel::Cover's own output order is random (runs with equal start
# times), outputs that differ only in that order count as identical.
#
# Environment:
#   COVER_ARGS  extra options for both tools, e.g. "-select_re ^lib -silent"
#   HTML_ARGS   options for -report html only, e.g. "-unified -data"
#   TEXT_ARGS   options for -report text only: "-annotation git"
#   TEMPLATE_LIB  where to find Template, if not in PERL5LIB
#   EXTRA_DBS   pristine databases to merge in (`cover db extra...`)
#   NAME        label for the result line
# Prints one line: name, runs, files, cover time, nacre time, speedup, result.
set -euo pipefail

# `cover` reads the one format it is set to, and prefers Sereal if installed
export DEVEL_COVER_DB_FORMAT=${DEVEL_COVER_DB_FORMAT:-JSON}

ROOT=$(cd "$(dirname "$0")/.." && pwd)
NACRE=${NACRE:-$ROOT/target/release/nacre}
SRC=$(cd "$1" && pwd)
PRISTINE=$(cd "$2" && pwd)
WORK=${3:-$(mktemp -d "${TMPDIR:-/tmp}/nacre-compare.XXXXXX")}
NAME=${NAME:-$(basename "$PRISTINE")}
# SonarGeneric may live in the corpus libraries; only its run gets them
# (they could change what `cover` itself loads, e.g. Pod::Coverage).
SONAR_LIB="$ROOT/perl/lib:$ROOT/corpus/local/lib/perl5${PERL5LIB:+:$PERL5LIB}"
SONAR=0
PERL5LIB=$SONAR_LIB perl -MDevel::Cover::Report::SonarGeneric -e1 2>/dev/null && SONAR=1
EDITOR_LIB="${TEMPLATE_LIB:+$TEMPLATE_LIB:}${PERL5LIB:-}"
EDITORS=
if PERL5LIB=$EDITOR_LIB perl -MTemplate -e1 2>/dev/null; then EDITORS="vim nvim"; fi
COVER=$(command -v cover)
set -f  # split on spaces, but leave globs for cover to expand
EXTRA=(${EXTRA_DBS:-})
ARGS=(${COVER_ARGS:-})
HTML=(${HTML_ARGS:-})
TEXT=(${TEXT_ARGS:-})
set +f

mkdir -p "$WORK"
WORK=$(cd "$WORK" && pwd)
# Each tool gets its own tree: db/ (json run), text_db/ (text run),
# extra<N>/ and text_extra<N>/ (databases merged in, which `cover` also
# merges in place), out/.
for t in dc nacre; do
  rm -rf "${WORK:?}/$t"; mkdir -p "$WORK/$t"
  cp -R "$PRISTINE" "$WORK/$t/db"
  cp -R "$PRISTINE" "$WORK/$t/text_db"
  cp -R "$PRISTINE" "$WORK/$t/write_db"
  cp -R "$PRISTINE" "$WORK/$t/inplace_db"
  [[ $SONAR == 1 ]] && cp -R "$PRISTINE" "$WORK/$t/sonar_db"
  i=0
  while [[ $i -lt ${#EXTRA[@]} ]]; do
    cp -R "${EXTRA[$i]}" "$WORK/$t/extra$i"
    cp -R "${EXTRA[$i]}" "$WORK/$t/text_extra$i"
    cp -R "${EXTRA[$i]}" "$WORK/$t/write_extra$i"
    cp -R "${EXTRA[$i]}" "$WORK/$t/inplace_extra$i"
    [[ $SONAR == 1 ]] && cp -R "${EXTRA[$i]}" "$WORK/$t/sonar_extra$i"
    i=$((i + 1))
  done
done
rm -rf "$WORK/merged_out" "$WORK/nmerge_db" "$WORK/nmerge_out"
runs=$(ls "$PRISTINE/runs" 2>/dev/null | wc -l | tr -d ' ')

extras() { # tool prefix -> sets X to the extra database paths (bash 3.2)
  X=()
  local i=0
  while [[ $i -lt ${#EXTRA[@]} ]]; do X+=("$WORK/$1/$2extra$i"); i=$((i + 1)); done
}

# Wall time of a command, measured from inside one perl so startup of the
# timer itself isn't counted.
timed() { # outfile errfile cmd...
  perl -MTime::HiRes=time -e 'my ($o,$e)=splice @ARGV,0,2; my $t=time;
    open STDOUT, ">", $o or die; open STDERR, ">", $e or die;
    my $rc = system @ARGV;
    open my $fh, ">", "$o.time" or die; printf $fh "%.4f", time-$t; exit($rc>>8)' "$@"
}
"$NACRE" --version >/dev/null  # first exec of a new binary is slow on macOS
cd "$SRC"

run() { # tool command...
  local t=$1; shift
  extras "$t" ""
  timed "$WORK/$t.stdout" "$WORK/$t.stderr" "$@" -report json \
    -outputdir "$WORK/$t/out" "$WORK/$t/db" ${X[@]+"${X[@]}"} ${ARGS[@]+"${ARGS[@]}"} || true
  extras "$t" text_
  "$@" -report text ${TEXT[@]+"${TEXT[@]}"} "$WORK/$t/text_db" ${X[@]+"${X[@]}"} ${ARGS[@]+"${ARGS[@]}"} \
    >"$WORK/$t.text" 2>"$WORK/$t.text.stderr" || true
}
html() { # tool command...
  local t=$1; shift
  extras "$t" text_
  "$@" -report html ${HTML[@]+"${HTML[@]}"} -outputdir "$WORK/$t/html" \
    "$WORK/$t/text_db" ${X[@]+"${X[@]}"} ${ARGS[@]+"${ARGS[@]}"} \
    >"$WORK/$t.html.stdout" 2>"$WORK/$t.html.stderr" || true
}
lists() { # tool command...
  local t=$1 r; shift
  extras "$t" text_
  "$@" -silent -nosummary -report compilation "$WORK/$t/text_db" ${X[@]+"${X[@]}"} \
    ${ARGS[@]+"${ARGS[@]}"} >"$WORK/$t.compilation" 2>/dev/null || true
  [[ $t == dc ]] && set -- "$ROOT/scripts/cover-editor.pl" "$COVER"
  for r in $EDITORS; do
    PERL5LIB=$EDITOR_LIB "$@" -nosummary -report $r -outputdir "$WORK/$t/editor" \
      "$WORK/$t/text_db" ${X[@]+"${X[@]}"} ${ARGS[@]+"${ARGS[@]}"} >"$WORK/$t.$r.stdout" 2>/dev/null || true
  done
}
write() { # tool command...
  local t=$1; shift
  extras "$t" write_
  "$@" -write "$WORK/$t/written" "$WORK/$t/write_db" ${X[@]+"${X[@]}"} \
    >"$WORK/$t.write.stdout" 2>"$WORK/$t.write.stderr" || true
  extras "$t" inplace_
  "$@" "$WORK/$t/inplace_db" ${X[@]+"${X[@]}"} -silent -write \
    >"$WORK/$t.inplace.stdout" 2>"$WORK/$t.inplace.stderr" || true
  cover -silent -nosummary -report json -outputdir "$WORK/$t/inplace_out" \
    "$WORK/$t/inplace_db" >/dev/null 2>&1 || true
}
run dc cover
run nacre "$NACRE" cover
WRITES=0
[[ $DEVEL_COVER_DB_FORMAT == JSON ]] && WRITES=1
if [[ $WRITES == 1 ]]; then
  write dc cover
  write nacre "$NACRE" cover
fi
lists dc cover
lists nacre "$NACRE" cover
html dc cover
html nacre "$NACRE" cover
if [[ $SONAR == 1 ]]; then
  extras dc sonar_
  PERL5LIB=$SONAR_LIB NACRE_SONAR_OUT="$WORK/dc.sonar.xml" perl -MDevel::Nacre::SonarOut "$COVER" -silent \
    -report SonarGeneric "$WORK/dc/sonar_db" ${X[@]+"${X[@]}"} ${ARGS[@]+"${ARGS[@]}"} \
    >/dev/null 2>"$WORK/dc.sonar.stderr" || true
  extras nacre sonar_
  "$NACRE" cover -silent -report SonarGeneric -outputdir "$WORK/nacre/sonar_out" \
    "$WORK/nacre/sonar_db" ${X[@]+"${X[@]}"} ${ARGS[@]+"${ARGS[@]}"} \
    >/dev/null 2>"$WORK/nacre.sonar.stderr" || true
  [[ -e $WORK/nacre/sonar_out/sonar_generic.xml ]] &&
    mv "$WORK/nacre/sonar_out/sonar_generic.xml" "$WORK/nacre.sonar.xml"
  # Files nacre leaves out (no statement data) are where SonarGeneric dies:
  # compare against SonarGeneric run without them. Names are read as bytes,
  # i.e. the characters Devel::Cover holds.
  LEFT_OUT=()
  while IFS= read -r re; do LEFT_OUT+=(-ignore_re "$re"); done < <(
    perl -ne 'print "^", join("", map { /[A-Za-z0-9_\/]/ ? $_ : ord() < 128 ? "\\$_" : sprintf "\\x{%x}", ord } split //, $1), "\$\n" if /^nacre: sonar_generic\.xml: left out (.*): no statement data$/' \
      "$WORK/nacre.sonar.stderr")
  if [[ ${#LEFT_OUT[@]} -gt 0 ]]; then
    rm -rf "$WORK/dc/sonar_db" && cp -R "$PRISTINE" "$WORK/dc/sonar_db"
    extras dc sonar_
    PERL5LIB=$SONAR_LIB NACRE_SONAR_OUT="$WORK/dc.sonar.xml" perl -MDevel::Nacre::SonarOut "$COVER" -silent \
      -report SonarGeneric "$WORK/dc/sonar_db" ${X[@]+"${X[@]}"} ${ARGS[@]+"${ARGS[@]}"} "${LEFT_OUT[@]}" \
      >/dev/null 2>"$WORK/dc.sonar.stderr" || true
    SONAR_NOTE=" (sonar: $(( ${#LEFT_OUT[@]} / 2 )) statement-less file(s) left out)"
  fi
fi
dc_t=$(cat "$WORK/dc.stdout.time"); nacre_t=$(cat "$WORK/nacre.stdout.time")

# Interop: nacre on the database cover merged; cover on one nacre merged.
# (nacre merges JSON databases only.)
NMERGE=0
[[ ${#EXTRA[@]} -eq 0 && ${DEVEL_COVER_DB_FORMAT:-JSON} == JSON ]] && NMERGE=1
if [[ $NMERGE == 1 ]]; then
  cp -R "$PRISTINE" "$WORK/nmerge_db"
  "$NACRE" merge --db "$WORK/nmerge_db" >/dev/null
fi
extras dc ""
"$NACRE" cover -silent -nosummary -report json -outputdir "$WORK/merged_out" \
  "$WORK/dc/db" ${X[@]+"${X[@]}"} ${ARGS[@]+"${ARGS[@]}"} >/dev/null 2>&1 || true
if [[ $NMERGE == 1 ]]; then
  cover -silent -nosummary -report json -outputdir "$WORK/nmerge_out" \
    "$WORK/nmerge_db" ${ARGS[@]+"${ARGS[@]}"} >/dev/null 2>&1 || true
fi

for t in dc nacre; do
  sed -e "s|$WORK/$t/|<W>/|g" "$WORK/$t.stdout" >"$WORK/$t.stdout.n"
  sed -e "s|$WORK/$t/|<W>/|g" "$WORK/$t.text" >"$WORK/$t.text.n"
done

# The version column of `-annotation git` is always blank in `cover`'s
if [[ " ${TEXT_ARGS:-} " == *" git "* ]]; then
  grep -qE '^.{10}[0-9a-f]{8} ' "$WORK/nacre.text.n" || echo "no versions" >>"$WORK/nacre.text.n"
  LC_ALL=C sed -E 's/^(.{10})[0-9a-f]{8} /\1         /' "$WORK/nacre.text.n" >"$WORK/nacre.text.n2"
  mv "$WORK/nacre.text.n2" "$WORK/nacre.text.n"
fi

same() { # normaliser a b: identical, or identical once normalised
  cmp -s "$2" "$3" && return 0
  cmp -s <("$ROOT/scripts/$1" "$2") <("$ROOT/scripts/$1" "$3") \
    && { tie_note=" (run ties reordered)"; return 0; }
  return 1
}
missing() { [[ ! -e $1 ]]; }
result= tie_note=
if missing "$WORK/dc/out/cover.json"; then
  missing "$WORK/nacre/out/cover.json" || result="JSON-DIFF"
else
  same normalize-json.pl "$WORK/dc/out/cover.json" "$WORK/nacre/out/cover.json" || result="JSON-DIFF"
  same normalize-json.pl "$WORK/dc/out/cover.json" "$WORK/merged_out/cover.json" || result="$result MERGED-DIFF"
  if [[ $NMERGE == 1 ]]; then
    same normalize-json.pl "$WORK/dc/out/cover.json" "$WORK/nmerge_out/cover.json" || result="$result NACRE-MERGE-DIFF"
  fi
fi
same normalize-stdout.pl "$WORK/dc.stdout.n" "$WORK/nacre.stdout.n" || result="$result STDOUT-DIFF"
same normalize-stdout.pl "$WORK/dc.text.n" "$WORK/nacre.text.n" || result="$result TEXT-DIFF"
"$ROOT/scripts/same-compilation.pl" "$WORK/dc.compilation" "$WORK/nacre.compilation" \
  >"$WORK/compilation.diff" || result="$result COMPILATION-DIFF"
for r in $EDITORS; do
  case $r in vim) f=coverage.vim ;; *) f=coverage.lua ;; esac
  "$ROOT/scripts/same-editor.pl" "$WORK/dc/editor/$f" "$WORK/nacre/editor/$f" >"$WORK/$r.diff" 2>&1 ||
    result="$result $(echo $r | tr a-z A-Z)-DIFF"
  cmp -s <(tail -1 "$WORK/dc.$r.stdout" | sed "s|$WORK/dc/|<W>/|g") \
    <(tail -1 "$WORK/nacre.$r.stdout" | sed "s|$WORK/nacre/|<W>/|g") ||
    result="$result $(echo $r | tr a-z A-Z)-STDOUT-DIFF"
done
"$ROOT/scripts/same-html.pl" "$WORK/dc/html" "$WORK/nacre/html" "$WORK/dc" "$WORK/nacre" \
  >"$WORK/html.diff" || result="$result HTML-DIFF"
if [[ $WRITES == 1 ]]; then
  "$ROOT/scripts/same-written-db.pl" "$WORK/dc/written" "$WORK/nacre/written" "$WORK/nacre/write_db" \
    >"$WORK/write.diff" || result="$result WRITE-DIFF"
  for t in dc nacre; do sed -e "s|$WORK/$t/|<W>/|g" "$WORK/$t.write.stdout" >"$WORK/$t.write.stdout.n"; done
  same normalize-stdout.pl "$WORK/dc.write.stdout.n" "$WORK/nacre.write.stdout.n" || result="$result WRITE-STDOUT-DIFF"
  if missing "$WORK/dc/inplace_out/cover.json" || missing "$WORK/nacre/inplace_out/cover.json"; then
    result="$result INPLACE-MISSING"
  else
    same normalize-json.pl "$WORK/dc/inplace_out/cover.json" "$WORK/nacre/inplace_out/cover.json" ||
      result="$result INPLACE-DIFF"
  fi
  if [[ -n $(ls "$WORK/nacre/inplace_db/runs" 2>/dev/null) ]]; then result="$result INPLACE-RUNS-LEFT"; fi
  diff -r "$PRISTINE" "$WORK/nacre/write_db" >/dev/null || result="$result WRITE-CHANGED-INPUT"
fi
if [[ $SONAR == 1 ]]; then
  if [[ -e $WORK/dc.sonar.xml || -e $WORK/nacre.sonar.xml ]]; then
    cmp -s "$WORK/dc.sonar.xml" "$WORK/nacre.sonar.xml" || result="$result SONAR-DIFF"
  fi
fi
if [[ -z $result ]]; then result="ok$tie_note${SONAR_NOTE:-}"; else result="${result# } (see $WORK)"; fi

files=$(awk '/^-+ /{n++; next} n==2' "$WORK/nacre.stdout" | grep -vc '^Total ' || true)
perl -e 'my ($n,$r,$f,$dc,$na,$res)=@ARGV;
  printf "%-36s %6d runs %5d files  cover %8.3fs  nacre %7.3fs  %7.1fx  %s\n",
  $n,$r,$f,$dc,$na,$dc/($na||1e-9),$res' "$NAME" "$runs" "$files" "$dc_t" "$nacre_t" "$result"
[[ $result == ok* ]]
