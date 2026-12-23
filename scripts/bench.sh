#!/usr/bin/env bash
# Collation scaling: replicate a real database's runs K times (fresh run
# ids, same coverage) and time `cover` vs `nacre report` at each size.
#
#   scripts/bench.sh <source dir> <pristine cover_db> [K ...]
#
# Prints a markdown table row per K: runs, wall time and peak RSS for both,
# speedup, and whether cover.json matched.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
NACRE=${NACRE:-$ROOT/target/release/nacre}
SRC=$(cd "$1" && pwd)
PRISTINE=$(cd "$2" && pwd)
shift 2
KS=("${@:-1 2 5 10 20}")
[[ $# -eq 0 ]] && KS=(1 2 5 10 20)
WORK=${WORK:-$(mktemp -d "${TMPDIR:-/tmp}/nacre-bench.XXXXXX")}

make_db() { # k -> $WORK/k<k>/db
  local k=$1 out=$WORK/k$1/db
  rm -rf "$WORK/k$1"; mkdir -p "$out"
  cp -R "$PRISTINE/structure" "$out/structure"
  [[ -f $PRISTINE/digests ]] && cp "$PRISTINE/digests" "$out/"
  perl -e '
    my ($src, $dst, $k) = @ARGV;
    opendir my $d, "$src/runs" or die;
    my @runs = sort grep !/^\./, readdir $d;
    for my $i (0 .. $k - 1) {
      for my $r (@runs) {
        open my $in, "<", "$src/runs/$r/cover.14" or next;
        local $/; my $j = <$in>;
        my $id = sprintf "%s%03d", $r, $i;     # unique, sorts after the original
        $j =~ s/^\{"runs":\{"[^"]+"/{"runs":{"$id"/ or die "unexpected layout in $r";
        mkdir "$dst/runs"; mkdir "$dst/runs/$id" or die;
        open my $out, ">", "$dst/runs/$id/cover.14" or die;
        print $out $j;
      }
    }' "$PRISTINE" "$out" "$k"
}

measure() { # outfile cmd... ; writes "<secs> <maxrss bytes>" to outfile.m
  local o=$1; shift
  /usr/bin/time -l "$@" >"$o" 2>"$o.err" || true
  perl -ne 'BEGIN{$/=undef} my ($r)=/(\d+\.\d+) real/; my ($m)=/(\d+)\s+maximum resident set size/;
    print "$r $m\n"' "$o.err" >"$o.m"
}

"$NACRE" --version >/dev/null
echo "| runs | cover | cover RSS | nacre | nacre RSS | speedup | match |"
echo "|-----:|------:|----------:|------:|----------:|--------:|:-----:|"
for k in "${KS[@]}"; do
  make_db "$k"
  cp -R "$WORK/k$k/db" "$WORK/k$k/db_nacre"
  runs=$(ls "$WORK/k$k/db/runs" | wc -l | tr -d ' ')
  (cd "$SRC" && measure "$WORK/k$k/cover.out" cover -silent -report json -outputdir "$WORK/k$k/dc_out" "$WORK/k$k/db")
  (cd "$SRC" && measure "$WORK/k$k/nacre.out" "$NACRE" report --json --db "$WORK/k$k/db_nacre" --outputdir "$WORK/k$k/nacre_out")
  read -r ct cm <"$WORK/k$k/cover.out.m"; read -r nt nm <"$WORK/k$k/nacre.out.m"
  match=no
  if cmp -s <("$ROOT/scripts/normalize-json.pl" "$WORK/k$k/dc_out/cover.json") \
            <("$ROOT/scripts/normalize-json.pl" "$WORK/k$k/nacre_out/cover.json"); then match=yes; fi
  perl -e 'my ($r,$ct,$cm,$nt,$nm,$m)=@ARGV;
    printf "| %d | %.2fs | %d MB | %.3fs | %d MB | %.0fx | %s |\n",
      $r,$ct,$cm/1048576,$nt,$nm/1048576,$ct/($nt||0.001),$m' "$runs" "$ct" "$cm" "$nt" "$nm" "$match"
  rm -rf "$WORK/k$k"
done
