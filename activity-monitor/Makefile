PREFIX ?= $(HOME)/.local

.PHONY: build test install
build:
	cargo build --release
test:
	cargo test
install:
	cargo install --locked --path . --root $(PREFIX)
	install -Dm755 -t $(PREFIX)/bin scripts/activity-monitor-toggle scripts/activity-monitor-detach
