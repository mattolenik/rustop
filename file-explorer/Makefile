PREFIX ?= $(HOME)/.local
CONFIG ?= $(or $(XDG_CONFIG_HOME),$(HOME)/.config)
# Read in the Rustop session alone: other sessions keep their file manager. (So the launcher entry names no type
# either: with `MimeType=inode/directory` it would be the first program for folders that every session finds.)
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
# The file is written only where there is none, and only by an install into ~/.local: one into another PREFIX
# leaves the session as it is. A link that leads nowhere is somebody's file too, with nothing in it to read.
	@defaults=; \
	if [ -e "$(MIMEAPPS)" ]; then \
	  defaults="$$(sed -n '/^\[Default Applications\]/,/^\[/p' "$(MIMEAPPS)")"; \
	elif [ ! -L "$(MIMEAPPS)" ] && [ "$(PREFIX)" = "$(HOME)/.local" ]; then \
	  mkdir -p "$(CONFIG)" && printf '%s\n' '[Default Applications]' '$(FOLDERS)' >"$(MIMEAPPS)"; exit; \
	fi; \
	if printf '%s\n' "$$defaults" | grep -qxF '$(FOLDERS)'; then exit 0; fi; \
	if printf '%s\n' "$$defaults" | grep -q '^ *inode/directory *='; then how='put this line in place of the inode/directory line'; else how='add this line'; fi; \
	printf '%s\n' '' "To open folders in Files, $$how in $(MIMEAPPS), under [Default Applications]:" '  $(FOLDERS)'
