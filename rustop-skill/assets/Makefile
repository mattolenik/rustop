PREFIX ?= $(HOME)/.local

.PHONY: build test install
build:
	cargo build --release
test:
	cargo test
# The toggle is for a program opened from the bar or a key, the .desktop entry for one that stands
# on its own in the launcher: delete the line that does not apply.
install:
	cargo install --locked --path . --root $(PREFIX)
	install -Dm755 -t $(PREFIX)/bin scripts/__NAME__-toggle
	install -Dm644 __NAME__.desktop $(PREFIX)/share/applications/me.olenik.__NAME__.desktop
