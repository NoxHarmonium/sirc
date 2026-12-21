# Frontend prototype (E4.1)

A throwaway program for the decision in [../frontend-toolkit-adr.md](../frontend-toolkit-adr.md). It shows a 256x224
framebuffer scaled into a window, plays a 440 Hz tone and reads the keyboard and a gamepad. It is not part of the
Cargo workspace, so nothing in CI builds it.

Desktop:

```sh
cargo run --release                # arrow keys move the square; any key starts the tone; Esc quits
cargo run --release -- --smoke 3   # run for 3 seconds, start the tone at once, print frames and audio played
```

Browser (needs `trunk` and the `wasm32-unknown-unknown` target; open the printed address, then click the page):

```sh
trunk serve --release
```
