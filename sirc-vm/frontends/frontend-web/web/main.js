// The page around the simulator: loads the images, then each frame reads the controls, runs the
// console and shows and plays what it made.

// The switch bits of the standard pad, as in `frontend::pad::PadButtons`.
const UP = 0x800, DOWN = 0x400, LEFT = 0x200, RIGHT = 0x100;
const A = 0x80, B = 0x40, C = 0x20, D = 0x10, SELECT = 0x08, START = 0x04, Y = 0x02, X = 0x01;

// The same keys and buttons as the desktop window.
const KEYS = {
  ArrowUp: UP, ArrowDown: DOWN, ArrowLeft: LEFT, ArrowRight: RIGHT,
  KeyZ: A, KeyX: B, KeyC: C, KeyV: D, KeyA: Y, KeyS: X, ShiftRight: SELECT, Enter: START,
};
// By index in the browser's "standard" gamepad layout.
const BUTTONS = [[12, UP], [13, DOWN], [14, LEFT], [15, RIGHT], [0, A], [1, B], [2, C], [3, D],
  [8, SELECT], [9, START], [4, Y], [5, X]];
const STICK_THRESHOLD = 0.5;

const canvas = document.getElementById("screen");
const context = canvas.getContext("2d");
const status = document.getElementById("status");
const startButton = document.getElementById("start");

// `tapped` keeps a key that went down and up again between two frames until a frame has seen it.
let keys = 0, tapped = 0;
for (const [type, pressed] of [["keydown", true], ["keyup", false]]) {
  window.addEventListener(type, (event) => {
    const bit = KEYS[event.code];
    if (bit === undefined) return;
    event.preventDefault();
    keys = pressed ? keys | bit : keys & ~bit;
    if (pressed) tapped |= bit;
  });
}
window.addEventListener("blur", () => { keys = 0; tapped = 0; });

function gamepadBits(gamepad) {
  let bits = 0;
  for (const [index, bit] of BUTTONS) {
    if (gamepad.buttons[index]?.pressed) bits |= bit;
  }
  const [x = 0, y = 0] = gamepad.axes;
  if (x <= -STICK_THRESHOLD) bits |= LEFT;
  if (x >= STICK_THRESHOLD) bits |= RIGHT;
  if (y <= -STICK_THRESHOLD) bits |= UP;
  if (y >= STICK_THRESHOLD) bits |= DOWN;
  return bits;
}

// Port 1 is the keyboard with the first gamepad; a second gamepad is port 2.
function ports() {
  const [first, second] = [...navigator.getGamepads()].filter(Boolean);
  const keyboard = keys | tapped;
  tapped = 0;
  return [keyboard | (first ? gamepadBits(first) : 0), second ? gamepadBits(second) : -1];
}

const loadModule = async () => {
  const response = await fetch("sircle.wasm");
  if (!response.ok) throw new Error("sircle.wasm is missing: run `make serve`");
  const { instance } = await WebAssembly.instantiate(await response.arrayBuffer(), {});
  return instance.exports;
};

// An image next to the page, if `make serve` was given one.
const fetchImage = async (name) => {
  const response = await fetch(name, { cache: "no-store" });
  return response.ok ? new Uint8Array(await response.arrayBuffer()) : null;
};

let images = { rom: null, cartridge: null };

function ready() {
  startButton.disabled = !(images.rom || images.cartridge);
  status.textContent = startButton.disabled ? "Choose a ROM and a cartridge." : "Ready.";
}

async function startAudio(sampleRate) {
  const audio = new AudioContext({ sampleRate });
  await audio.audioWorklet.addModule("audio-worklet.js");
  const node = new AudioWorkletNode(audio, "sircle", { outputChannelCount: [2] });
  node.connect(audio.destination);
  await audio.resume();
  return node.port;
}

async function run(wasm) {
  const text = () => new TextDecoder().decode(
    new Uint8Array(wasm.memory.buffer, wasm.sirc_error(), wasm.sirc_error_length()));
  for (const [image, buffer] of [[images.rom, wasm.sirc_rom_buffer], [images.cartridge, wasm.sirc_cartridge_buffer]]) {
    const length = image ? image.length : 0;
    const at = buffer(length);
    if (length) new Uint8Array(wasm.memory.buffer, at, length).set(image);
  }
  if (!wasm.sirc_start()) throw new Error(text());

  const speaker = await startAudio(wasm.sirc_sample_rate());
  let due = performance.now();
  let shown = 0, spent = 0, since = due;

  const tick = (now) => {
    // Real time sets the pace, not the display's refresh rate. After a long gap (a hidden tab), or
    // on a computer that cannot keep up, the console slows down and does not race to catch up.
    const period = 1000 / (wasm.sirc_frame_rate() || 60);
    due = Math.max(due, now - 2 * period);
    let ran = false;
    try {
      while (due <= now) {
        const before = performance.now();
        const running = wasm.sirc_run_frame(...ports());
        spent += performance.now() - before;
        shown += 1;
        due += period;
        ran = true;
        const sound = new Int16Array(wasm.memory.buffer, wasm.sirc_sound(), wasm.sirc_sound_length()).slice();
        speaker.postMessage(sound, [sound.buffer]);
        if (!running) {
          status.textContent = "The program stopped the console.";
          return;
        }
      }
    } catch (error) {
      status.textContent = `The simulator stopped: ${text() || error.message}`;
      return;
    }
    const [width, height] = [wasm.sirc_width(), wasm.sirc_height()];
    if (ran && width) {
      if (canvas.width !== width || canvas.height !== height) Object.assign(canvas, { width, height });
      const pixels = new Uint8ClampedArray(wasm.memory.buffer, wasm.sirc_picture(), width * height * 4);
      context.putImageData(new ImageData(pixels, width, height), 0, 0);
    }
    if (now - since >= 1000) {
      status.textContent = `${(shown * 1000 / (now - since)).toFixed(1)} frames a second, `
        + `${(spent / shown).toFixed(1)} ms of work each`;
      shown = 0; spent = 0; since = now;
    }
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}

async function main() {
  const wasm = await loadModule();
  images = { rom: await fetchImage("rom.bin"), cartridge: await fetchImage("cartridge.bin") };
  for (const name of ["rom", "cartridge"]) {
    document.getElementById(name).addEventListener("change", async (event) => {
      const file = event.target.files[0];
      images[name] = file ? new Uint8Array(await file.arrayBuffer()) : null;
      ready();
    });
  }
  startButton.addEventListener("click", async () => {
    startButton.disabled = true;
    startButton.blur();
    document.getElementById("pickers").hidden = true;
    try {
      await run(wasm);
    } catch (error) {
      status.textContent = error.message;
    }
  });
  ready();
}

main().catch((error) => { status.textContent = error.message; });
