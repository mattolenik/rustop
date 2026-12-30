PREFIX ?= $(HOME)/.local
# Where the programs look for the schemes: `scheme_dirs` in src/scheme.rs.
THEMES = $(or $(XDG_DATA_HOME),$(PREFIX)/share)/rustop/themes

.PHONY: build test install
build:
	cargo build --release --all-features
test:
	cargo test --all-features
# Read-only: what is written to the `theme` link lands in the scheme file it points at.
install:
	install -Dm444 -t $(THEMES) schemes/*.yaml
