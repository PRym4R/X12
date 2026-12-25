PREFIX ?= /usr/local
DESTDIR ?=
DOXYGEN ?= doxygen
root := $(DESTDIR)$(PREFIX)
export CARGO_TARGET_DIR := $(CURDIR)/target

.PHONY: all build hello demo test docs install uninstall
all: hello

build:
	cargo build --workspace --release --locked --offline

hello: build
	$(CC) $(CPPFLAGS) $(CFLAGS) -Wall -Wextra -Werror -Iinclude examples/hello.c \
		$(LDFLAGS) target/release/libx12.a -lpthread -ldl -lm $(LDLIBS) -o target/hello

demo: hello
	python3 tools/demo.py
	X12_SERVER=target/release/x12-server python3 examples/snapshot.py
	@echo "Landscape snapshot: target/display.png"

test:
	sh tools/check.sh

docs:
	mkdir -p target
	$(DOXYGEN) Doxyfile

install: build
	install -Dm755 target/release/x12-server "$(root)/bin/x12-server"
	install -Dm755 target/release/x12-info "$(root)/bin/x12-info"
	install -Dm644 target/release/libx12.a "$(root)/lib/libx12.a"
	install -Dm644 include/x12.h "$(root)/include/x12.h"
	{ printf 'prefix=%s\n' "$(PREFIX)"; cat tools/x12.pc.in; } > target/x12.pc
	install -Dm644 target/x12.pc "$(root)/lib/pkgconfig/x12.pc"

uninstall:
	rm -f -- "$(root)/bin/x12-server" "$(root)/bin/x12-info" "$(root)/lib/libx12.a" \
		"$(root)/include/x12.h" "$(root)/lib/pkgconfig/x12.pc"
