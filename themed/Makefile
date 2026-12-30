PREFIX ?= $(HOME)/.local

.PHONY: build test install
build:
	cargo build --release
test:
	cargo test
# With the schemes, which it can point at only as files.
install:
	$(MAKE) -C ../rustop-common install
	cargo install --locked --path . --root $(PREFIX)
