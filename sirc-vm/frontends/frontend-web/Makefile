# The simulator as a web page. `make serve` builds it and serves it on this computer only.
# `make serve ROM=path CARTRIDGE=path` puts those images beside the page, so that it loads them itself.

PORT ?= 8000
DIST := dist
WASM := ../../target/wasm32-unknown-unknown/release/frontend_web.wasm

all: build

# SIMD makes it about a fifth faster, and every current browser has it.
build:
	RUSTFLAGS="-C target-feature=+simd128" cargo build --release --target wasm32-unknown-unknown -p frontend_web
	rm -rf $(DIST)
	mkdir -p $(DIST)
	cp web/* $(DIST)/
	cp $(WASM) $(DIST)/sircle.wasm
	$(if $(ROM),cp "$(ROM)" $(DIST)/rom.bin)
	$(if $(CARTRIDGE),cp "$(CARTRIDGE)" $(DIST)/cartridge.bin)

serve: build
	python3 -m http.server --bind 127.0.0.1 --directory $(DIST) $(PORT)

clean:
	rm -rf $(DIST)

.PHONY: all build serve clean
