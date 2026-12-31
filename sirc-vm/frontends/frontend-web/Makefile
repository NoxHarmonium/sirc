# The simulator as a web page. `make serve` builds it and serves it on this computer only. `dist/` is
# what GitHub Pages serves: the page, the released system ROM, diagnostics, SIRCNET cartridge and its
# download from `roms/`, and the demo scene, built from its example.
# `ROM=path` replaces the system ROM, and `CARTRIDGE=path` adds one more cartridge to the page.

PORT ?= 8000
DIST := dist
WASM := ../../target/wasm32-unknown-unknown/release/frontend_web.wasm
ROMS := ../../../roms
DEMO := ../../../examples/demo-scene
ROM ?= $(ROMS)/system-rom.bin
# Binaryen's optimiser, if it is installed. `WASM_OPT=wasm-opt` fails the build without it, as the
# published page's build does.
WASM_OPT ?= $(shell command -v wasm-opt)

all: build

# SIMD makes it about a fifth faster, and every current browser has it. `wasm-opt` takes another
# 5 to 10% off a frame.
build:
	RUSTFLAGS="-C target-feature=+simd128" cargo build --release --target wasm32-unknown-unknown -p frontend_web
	$(MAKE) -C $(DEMO) demo-scene.bin
	rm -rf $(DIST)
	mkdir -p $(DIST)
	cp -r web/* $(DIST)/
ifeq ($(WASM_OPT),)
	@echo "No wasm-opt (Binaryen), so the page will run 5 to 10% slower than the published one."
	cp $(WASM) $(DIST)/sircle.wasm
else
	"$(WASM_OPT)" -O3 $(WASM) -o $(DIST)/sircle.wasm
endif
	cp "$(ROM)" $(DIST)/system-rom.bin
	cp $(ROMS)/diag.bin $(ROMS)/sircnet.bin $(ROMS)/line-noise.sgm $(DEMO)/demo-scene.bin $(DIST)/
	$(if $(CARTRIDGE),cp "$(CARTRIDGE)" $(DIST)/cartridge.bin)

serve: build
	python3 -m http.server --bind 127.0.0.1 --directory $(DIST) $(PORT)

clean:
	rm -rf $(DIST)

.PHONY: all build serve clean
