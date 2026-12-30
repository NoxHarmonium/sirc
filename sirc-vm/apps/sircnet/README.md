# SIRCNET

The dial-in service for the SIRCLE is long gone. This program plays its modem and the service itself, so that the
access cartridge works again. [PROTOCOL.md](PROTOCOL.md) says what goes over the line.

```bash
cargo run -p sircnet
```

then run the console with `--serial-b tcp-connect:127.0.0.1:1994`. What you post is kept in `sircnet-data.txt` in the
directory it was started in (`--data` to choose). One service at a time may use a file, and it holds a `.lock` file beside it. Stop it before
editing the data by hand: it will not write over a change it has not read. `--download "TITLE=FILE"` puts a file in
the downloads list. `--help` lists the rest, including ways to make the line noisy.

The archive it starts from is [content/archive.txt](content/archive.txt). It is all placeholder for now.
