# Released ROMs

Built images from release v0.1.0 of the SIRCLE ROM sources, which are kept in a separate repository.

| File | What it is |
| --- | --- |
| `system-rom.bin` | The system ROM (SIRCLE system manual, "System ROM") |
| `diag.bin` | The diagnostic cartridge |

```sh
cargo run --release --manifest-path sirc-vm/Cargo.toml --bin sirc_vm -- \
    --rom roms/system-rom.bin --cartridge roms/diag.bin --enable-video \
    --enable-audio --optional-coprocessors dma,math
```

These are the only binaries in the repository besides the manuals. To update them, copy the files from a newer
release and change the version above.
