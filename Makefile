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

help:
	@echo "usage: make [debug=1]"