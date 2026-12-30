PREFIX ?= $(HOME)/.local

.PHONY: build test install
build:
	cargo build --release
test:
	cargo test
install:
	cargo install --locked --path . --root $(PREFIX)
	install -Dm644 file-preview.desktop $(PREFIX)/share/applications/me.olenik.file-preview.desktop
