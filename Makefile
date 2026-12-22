# Every folder with a Makefile is a project. `make build`, `make test`, or one project:
# `make build-weather`, `make test-weather`. Each project's Makefile has `build` and `test`.
PROJECTS := $(patsubst %/Makefile,%,$(wildcard */Makefile))

.PHONY: all build test
all: build
build: $(PROJECTS:%=build-%)
test: $(PROJECTS:%=test-%)

build-%:
	$(MAKE) -C $* build
test-%:
	$(MAKE) -C $* test
