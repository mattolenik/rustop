PREFIX ?= $(HOME)/.local
CONFIG ?= $(HOME)/.config

.PHONY: build test install
build:
	@:
# The config is checked by sway itself (it starts nothing), the scripts by the shell.
# Headless, so the check needs no display and opens nothing on one.
test:
	WLR_BACKENDS=headless sway -C -c sway/config
	sh -n rustop-session
	sh -n scripts/rustop-new-workspace
	sh -n scripts/rustop-screenshot
install:
	install -Dm755 -t $(PREFIX)/bin rustop-session scripts/rustop-new-workspace scripts/rustop-screenshot
	install -Dm644 -t $(PREFIX)/share/rustop/sway sway/config
	install -d $(CONFIG)/rustop/sway.d
	install -Dm644 -t $(CONFIG)/xdg-desktop-portal rustop-portals.conf
	@echo
	@echo 'One step needs root, once: the greeter can only list a session file outside your home folder.'
	@echo '  sudo install -Dm644 $(CURDIR)/rustop.desktop /usr/share/wayland-sessions/rustop.desktop'
