# based on https://gist.github.com/jlgerber/0f280236c2ee1b741dfe41a38d39a467

debug ?=

ifdef debug
  $(info debug is set, [debug] mode selected)
  release :=
  target :=debug
  extension :=debug
else
  $(info debug is unset, [release] mode selected)
  release :=--release
  target :=release
  extension :=
endif

build:
	cargo build $(release)

test:
	cargo test

all: build test

# Download + build the CPAN corpus and collect Devel::Cover data (slow, once).
corpus:
	scripts/corpus.sh fetch
	scripts/corpus.sh collect-all

# Differential test: nacre must match `cover` exactly.
compare: build
	scripts/fixtures.sh
	scripts/batches.sh
	scripts/xs.sh
	@for d in $$(scripts/corpus.sh list); do \
	  [ -d corpus/pristine/$$d ] || continue; \
	  scripts/compare.sh "$$(cat corpus/pristine/$$d.srcdir)" corpus/pristine/$$d /tmp/nacre-compare-$$d || exit 1; \
	done

# Collation scaling: Type-Tiny's runs replicated 1-20x.
bench: build
	scripts/bench.sh "$$(cat corpus/pristine/Type-Tiny.srcdir)" corpus/pristine/Type-Tiny 1 2 5 10 20

# Collection: where Devel::Cover's time goes, per step of its END work.
profile:
	scripts/dc-profile.sh Moo Type-Tiny Mojolicious PPI Template-Toolkit JSON-PP

# Collection: does Devel::Nacre::Accel leave the database identical? Checked
# in every test process (fork at exit, plain vs accelerated walk). Serial, so
# allow ~15 minutes; ACCEL_DISTS="Moo" for a quick run.
ACCEL_DISTS ?= Moo PPI Mojolicious Template-Toolkit
accel-check:
	scripts/accel-check.sh $(ACCEL_DISTS)

# Collection: does --per-test-runs give each batched test the run that a
# process of its own gives it? The fixtures and a suite of mocks; give a
# dist with PER_TEST_DIST=path.
per-test-check: build
	scripts/per-test-runs.sh $(PER_TEST_DIST)

.PHONY: build test all corpus compare bench profile accel-check per-test-check help

help:
	@echo "usage: make [debug=1] [build|test|corpus|compare|bench|profile|accel-check|per-test-check]"
