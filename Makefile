# Every folder with a Makefile is a project. `make build`, `make test`, `make install`, or one
# project: `make build-weather`, `make test-weather`, `make install-weather`. Each project's
# Makefile has `build`, `test` and `install` (into PREFIX, ~/.local unless set).
PROJECTS := $(patsubst %/Makefile,%,$(wildcard */Makefile))

.PHONY: all build test install
all: build
build: $(PROJECTS:%=build-%)
test: $(PROJECTS:%=test-%)
install: $(PROJECTS:%=install-%)

build-%:
	$(MAKE) -C $* build
test-%:
	$(MAKE) -C $* test
install-%:
	$(MAKE) -C $* install
