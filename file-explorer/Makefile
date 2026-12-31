PREFIX ?= $(HOME)/.local
CONFIG ?= $(or $(XDG_CONFIG_HOME),$(HOME)/.config)
# Read in the Rustop session alone: other sessions keep their file manager.
MIMEAPPS = $(CONFIG)/rustop-mimeapps.list
FOLDERS = inode/directory=me.olenik.file-explorer.desktop

.PHONY: build test install
build:
	cargo build --release
test:
	cargo test
install:
	cargo install --locked --path . --root $(PREFIX)
	install -Dm644 file-explorer.desktop $(PREFIX)/share/applications/me.olenik.file-explorer.desktop
	install -Dm644 -t $(PREFIX)/share/dbus-1/services org.freedesktop.FileManager1.service
	if command -v update-desktop-database >/dev/null; then update-desktop-database "$(PREFIX)/share/applications"; fi
	@if [ -e "$(MIMEAPPS)" ] || [ -L "$(MIMEAPPS)" ]; then \
	  defaults="$$(sed -n '/^\[Default Applications\]/,/^\[/p' "$(MIMEAPPS)")"; \
	  if printf '%s\n' "$$defaults" | grep -qxF '$(FOLDERS)'; then exit 0; fi; \
	  if printf '%s\n' "$$defaults" | grep -q '^ *inode/directory *='; then how='put this line in place of the inode/directory line'; else how='add this line'; fi; \
	  printf '%s\n' '' "To open folders in Files, $$how in $(MIMEAPPS), under [Default Applications]:" '  $(FOLDERS)'; \
	else \
	  mkdir -p "$(CONFIG)" && printf '%s\n' '[Default Applications]' '$(FOLDERS)' >"$(MIMEAPPS)"; \
	fi
