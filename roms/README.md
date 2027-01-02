# Released ROMs

Built images from release v0.8.0 of the SIRCLE ROM sources, which are kept in a separate repository.

| File | What it is |
| --- | --- |
| `system-rom.bin` | The system ROM (SIRCLE system manual, "System ROM") |
| `diag.bin` | The diagnostic cartridge |
| `devcart.bin` | The development cartridge: load, run and patch a program over serial |
| `sircnet.bin` | The SIRCNET access cartridge |
| `line-noise.sgm` | LINE NOISE, a game for SIRCNET to offer as a download |

```sh
cargo run --release --manifest-path sirc-vm/Cargo.toml --bin sirc_vm -- \
    --rom roms/system-rom.bin --cartridge roms/diag.bin --enable-video \
    --enable-audio --optional-coprocessors dma,math
```

The development cartridge takes programs from `sirclet` over the first serial port. Its RAM is kept in `dev.sav`.
Press Start to enter the monitor.

```sh
cargo run --release --manifest-path sirc-vm/Cargo.toml --bin sirc_vm -- \
    --rom roms/system-rom.bin --cartridge roms/devcart.bin --cartridge-save 500000:80000:dev.sav \
    --enable-video --enable-audio --play-audio --optional-coprocessors dma,math --serial-a tcp:4000
```

Then, from another terminal, send a program linked at `0x500000` (linker option `--segment-offset 5242880`):

```sh
cargo run --release --manifest-path sirc-vm/Cargo.toml -p toolchain --bin sirclet -- --run game.bin
```

SIRCNET needs the service in `sirc-vm/apps/sircnet` as well. Start it in one terminal:

```sh
cargo run --release --manifest-path sirc-vm/Cargo.toml -p sircnet -- \
    --number 555-7472 --download "LINE NOISE=roms/line-noise.sgm"
```

Then the cartridge in another. Its saves are kept in `sircnet.sav`.

```sh
cargo run --release --manifest-path sirc-vm/Cargo.toml --bin sirc_vm -- \
    --rom roms/system-rom.bin --cartridge roms/sircnet.bin --enable-video --play-audio --enable-audio \
    --optional-coprocessors dma,math --dev-devices --cartridge-save 500000:8000:sircnet.sav \
    --serial-b tcp-connect:127.0.0.1:1994
```

These are the only binaries in the repository besides the manuals. To update them, copy the files from a newer
release and change the version above.
