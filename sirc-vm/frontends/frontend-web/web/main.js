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
const warning = document.getElementById("warning");
const powerButton = document.getElementById("power");
const fullscreenButton = document.getElementById("fullscreen");
const tube = document.getElementById("tube");
const choice = document.getElementById("choice");
const cartridgeFile = document.getElementById("cartridge");
const romFile = document.getElementById("rom");

// The save memory fitted to a cartridge that leaves room for it: the system manual's save cartridge,
// 32K words at 0x500000. A cartridge starts at 0x400000.
const SAVE = { address: 0x500000, bytes: 0x10000 };
const SAVE_ROOM = (SAVE.address - 0x400000) * 2;
// Everything on the site shares the browser's storage, so the keys say whose they are.
const SAVE_PREFIX = "sircle.save.";
// The page's own cartridges keep their saves from one version to the next, so go by name.
const BUNDLED = ["demo-scene.bin", "diag.bin", "sircnet.bin"];

const toText = (bytes) => btoa(Array.from(bytes, (byte) => String.fromCharCode(byte)).join(""));
const fromText = (text) => Uint8Array.from(atob(text), (character) => character.charCodeAt(0));

// Fits the save memory with what was kept for this cartridge. Returns a function that keeps what it
// holds now, if that has changed, and returns a warning when it cannot. With a reason in `refused`,
// nothing is written and that is the warning.
function openSave(wasm, name, refused) {
  const key = SAVE_PREFIX + name;
  let held = new Uint8Array(SAVE.bytes);
  let unreadable = "";
  try {
    const text = localStorage.getItem(key);
    if (text !== null) held = fromText(text);
    if (held.length !== SAVE.bytes) throw new Error("wrong size");
  } catch {
    // The console still has its save memory. What is stored is left as it is, for whoever wants to
    // rescue it.
    held = new Uint8Array(SAVE.bytes);
    unreadable = "Saves last only until power off: the browser's stored save cannot be read.";
  }
  const at = wasm.sirc_save_buffer(SAVE.address, SAVE.bytes);
  new Uint8Array(wasm.memory.buffer, at, SAVE.bytes).set(held);
  if (unreadable || refused) return () => unreadable || refused;
  return () => {
    const from = wasm.sirc_save();
    const now = new Uint8Array(wasm.memory.buffer, from, SAVE.bytes);
    if (now.every((byte, index) => byte === held[index])) return "";
    try {
      localStorage.setItem(key, toText(now));
    } catch {
      return "The save could not be kept: the browser's storage is full or blocked.";
    }
    held = now.slice();
    return "";
  };
}

// What has been posted to SIRCNET, one record for every visit.
const POSTED_KEY = "sircle.sircnet.posted";

// SIRCNET's cartridge save holds a member ID, and the posts say whose it is, so only one tab at a
// time may write them. Returns `release` to give them up, or why this tab has not got them.
function claimSircnet() {
  const temporary = (why) => ({ refused: `Nothing from SIRCNET is kept: ${why}`, release: () => {} });
  // Browsers offer locks only to secure pages.
  if (!navigator.locks) return temporary("open this page with https.");
  return new Promise((resolve) => {
    navigator.locks.request("sircle.sircnet", { ifAvailable: true }, (lock) => {
      if (!lock) return resolve(temporary("it is open in another tab."));
      // The lock is held until this promise is settled.
      return new Promise((release) => resolve({ refused: "", release }));
    }).catch(() => resolve(temporary("the browser would not lock its storage.")));
  });
}

// Plugs SIRCNET into the console, with what was posted before and the program it offers. Returns a
// function that keeps what has been posted, and returns a note when it cannot.
function openSircnet(wasm, download, refused) {
  let held = "", note = refused;
  try {
    held = localStorage.getItem(POSTED_KEY) ?? "";
  } catch {
    note = "What you post is not kept: the browser's storage cannot be used.";
  }
  const fill = (buffer, bytes) => {
    const at = buffer(bytes.length);
    if (bytes.length) new Uint8Array(wasm.memory.buffer, at, bytes.length).set(bytes);
  };
  fill(wasm.sirc_download_buffer, download);
  fill(wasm.sirc_posted_buffer, new TextEncoder().encode(held));
  if (!wasm.sirc_plug_in_sircnet()) {
    // Start without it, and leave what is stored for whoever wants to rescue it.
    fill(wasm.sirc_posted_buffer, new Uint8Array());
    if (!wasm.sirc_plug_in_sircnet()) return () => "SIRCNET could not be started.";
    note = "Your old posts cannot be read, so new ones are not kept.";
  }
  return () => {
    const now = new Date();
    wasm.sirc_clock(now.getMonth() + 1, now.getDate(), now.getHours(), now.getMinutes());
    if (note) return note;
    const at = wasm.sirc_posted();
    const posted = new TextDecoder().decode(
      new Uint8Array(wasm.memory.buffer, at, wasm.sirc_posted_length()));
    if (posted === held) return "";
    try {
      localStorage.setItem(POSTED_KEY, posted);
    } catch {
      return "Your post could not be kept: the browser's storage is full or blocked.";
    }
    held = posted;
    return "";
  };
}

// Tells cartridges apart by what is in them, as two files can have one name. Not for security: the
// browser's own digests are only offered to secure pages.
function fingerprint(bytes) {
  let first = 0x811c9dc5, second = 0x01000193;
  for (const byte of bytes) {
    first = Math.imul(first ^ byte, 0x01000193);
    second = Math.imul(second ^ byte, 0x5bd1e995);
  }
  const hex = (word) => (word >>> 0).toString(16).padStart(8, "0");
  return `${bytes.length}.${hex(first)}${hex(second)}`;
}

// Lost progress matters more than the frame rate, so it has a line that nothing else writes over.
function warn(text) {
  if (warning.textContent !== text) warning.textContent = text;
  warning.hidden = !text;
}

// The art on the cartridge in the room, by what the menu is set to. Each is a file in `labels/`,
// stretched to the label's 5:3 (107 by 65 in room.jpg). Put your own there and name it here.
const LABELS = {
  "demo-scene.bin": "labels/demo-scene.svg",
  "sircnet.bin": "labels/sircnet.svg",
  "diag.bin": "labels/diag.svg",
};
// For a cartridge of the player's own.
const OTHER_LABEL = "labels/homebrew.svg";

// The console while it is switched on. Switching it off drops this, which ends its frame loop.
let session = null;

// `tapped` keeps a key that went down and up again between two frames until a frame has seen it.
let keys = 0, tapped = 0;

// Whether a key is meant for a control of the page's: Enter presses whichever has the focus, and a
// list or a file picker takes the arrows too.
function forThePage(event) {
  const control = event.target.closest?.("button, summary, a, select, input");
  return Boolean(control) && (event.code === "Enter" || control.matches("select, input"));
}

window.addEventListener("keydown", (event) => {
  const bit = KEYS[event.code];
  // While the console is off the keys work the page.
  if (bit === undefined || !session || forThePage(event)) return;
  event.preventDefault();
  // A key still held from pressing a button is not a press on the pad.
  if (event.repeat && !(keys & bit)) return;
  keys |= bit;
  tapped |= bit;
});
// A release always counts, wherever the focus has gone, so that no key sticks.
window.addEventListener("keyup", (event) => { keys &= ~(KEYS[event.code] ?? 0); });

const releaseKeys = () => { keys = 0; tapped = 0; };
window.addEventListener("blur", releaseKeys);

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

const fetchBytes = async (name) => {
  const response = await fetch(name, { cache: "no-cache" });
  if (!response.ok) throw new Error(`${name} is missing`);
  return new Uint8Array(await response.arrayBuffer());
};

const fileBytes = async (input) => {
  const file = input.files[0];
  return file ? new Uint8Array(await file.arrayBuffer()) : null;
};

// The system ROM and the cartridge the page is set to, either of which can be a file of the user's.
async function chosenImages() {
  const rom = await fileBytes(romFile) ?? await fetchBytes("system-rom.bin");
  let cartridge = null, name = choice.value;
  if (choice.value === "file") {
    cartridge = await fileBytes(cartridgeFile);
    if (!cartridge) throw new Error("Choose a cartridge file first, or pick another cartridge.");
  }
  else if (choice.value) cartridge = await fetchBytes(choice.value);
  // SIRCNET works without its download, so a missing one is only a warning.
  const download = name === "sircnet.bin"
    ? await fetchBytes("line-noise.sgm").catch(() => new Uint8Array()) : null;
  if (cartridge && !BUNDLED.includes(name)) name = `image.${fingerprint(cartridge)}`;
  return { rom, cartridge, name, download };
}

// Sound, or why there will be none. Call it straight from the click: a phone starts audio only for one.
function openSpeaker(sampleRate) {
  const audio = new AudioContext({ sampleRate });
  const resumed = audio.resume();
  // Browsers offer the worklet only to secure pages: https, or this computer.
  if (!audio.audioWorklet) {
    audio.close();
    return { post: () => {}, close: () => {}, ready: Promise.resolve(),
      note: window.isSecureContext ? "No sound in this browser." : "No sound: open this page with https." };
  }
  let node = null;
  return {
    post: (sound) => node.port.postMessage(sound, [sound.buffer]),
    close: () => audio.close(),
    ready: (async () => {
      await audio.audioWorklet.addModule("audio-worklet.js");
      node = new AudioWorkletNode(audio, "sircle", { outputChannelCount: [2] });
      node.connect(audio.destination);
      await resumed;
    })(),
    note: "",
  };
}

async function run(wasm, images, current) {
  const text = () => new TextDecoder().decode(
    new Uint8Array(wasm.memory.buffer, wasm.sirc_error(), wasm.sirc_error_length()));
  for (const [image, buffer] of [[images.rom, wasm.sirc_rom_buffer], [images.cartridge, wasm.sirc_cartridge_buffer]]) {
    const length = image ? image.length : 0;
    const at = buffer(length);
    if (length) new Uint8Array(wasm.memory.buffer, at, length).set(image);
  }
  const fitsSave = images.cartridge && images.cartridge.length <= SAVE_ROOM;
  // Claimed before anything stored is read, so that no other tab is still writing it.
  const claim = images.download ? await claimSircnet() : { refused: "", release: () => {} };
  current.release = claim.release;
  const keep = fitsSave ? openSave(wasm, images.name, claim.refused) : () => "";
  if (!wasm.sirc_start()) throw new Error(text());
  // A module that has stopped with a panic may not answer.
  const keepPosted = images.download ? openSircnet(wasm, images.download, claim.refused) : () => "";
  const missing = images.download?.length === 0 ? "SIRCNET's download is not available." : "";
  current.keep = () => {
    try {
      warn([...new Set([keep(), keepPosted(), missing])].filter(Boolean).join(" "));
    } catch { /* nothing to keep */ }
  };
  current.keep();

  await current.speaker.ready;
  let due = performance.now();
  let shown = 0, spent = 0, since = due;

  const tick = (now) => {
    if (session !== current) return;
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
        current.speaker.post(sound);
        if (!running) {
          halt(current, "The program stopped the console. Power off to start again.");
          return;
        }
      }
    } catch (error) {
      halt(current, `The simulator stopped: ${text() || error.message}`);
      return;
    }
    const [width, height] = [wasm.sirc_width(), wasm.sirc_height()];
    if (ran && width) {
      if (canvas.width !== width || canvas.height !== height) Object.assign(canvas, { width, height });
      const pixels = new Uint8ClampedArray(wasm.memory.buffer, wasm.sirc_picture(), width * height * 4);
      context.putImageData(new ImageData(pixels, width, height), 0, 0);
    }
    if (now - since >= 1000) {
      current.keep();
      status.textContent = `${(shown * 1000 / (now - since)).toFixed(1)} frames a second, `
        + `${(spent / shown).toFixed(1)} ms of work each. ${current.speaker.note}`;
      shown = 0; spent = 0; since = now;
    }
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}

function leaveFullScreen() {
  fullscreenButton.disabled = true;
  if (document.fullscreenElement) document.exitFullscreen();
}

// The console has stopped by itself. Its last picture stays, and the page comes back with the reason,
// which is not on show in full screen.
// Keeps what there is for the last time, then lets another tab have SIRCNET.
function finish(current) {
  current.keep?.();
  current.keep = null;
  current.release?.();
}

function halt(current, message) {
  finish(current);
  current.speaker.close();
  current.speaker = null;
  releaseKeys();
  leaveFullScreen();
  status.textContent = message;
}

function powerOff() {
  finish(session);
  session.speaker?.close();
  session = null;
  releaseKeys();
  leaveFullScreen();
  context.clearRect(0, 0, canvas.width, canvas.height);
  document.body.classList.remove("on");
  powerButton.textContent = "Power on";
  choice.disabled = cartridgeFile.disabled = romFile.disabled = false;
  status.textContent = "Off.";
}

// A new instance of the module each time, so nothing is left over from the last run.
async function powerOn(module, sampleRate) {
  const current = { speaker: openSpeaker(sampleRate) };
  session = current;
  powerButton.textContent = "Power off";
  powerButton.disabled = true;
  choice.disabled = cartridgeFile.disabled = romFile.disabled = true;
  status.textContent = "Loading...";
  warn("");
  try {
    const { exports } = await WebAssembly.instantiate(module, {});
    const images = await chosenImages();
    await run(exports, images, current);
    document.body.classList.add("on");
    fullscreenButton.disabled = false;
  } catch (error) {
    powerOff();
    status.textContent = error.message;
  }
  powerButton.disabled = false;
}

// A tab that is closed or put away may not run another frame.
window.addEventListener("pagehide", () => session?.keep?.());
document.addEventListener("visibilitychange", () => { if (document.hidden) session?.keep?.(); });

async function main() {
  const module = await WebAssembly.compile(await fetchBytes("sircle.wasm"));
  // Audio has to be opened at the click, before the console that will fill it is switched on.
  const sampleRate = (await WebAssembly.instantiate(module, {})).exports.sirc_sample_rate();

  // `make serve CARTRIDGE=path` puts one more beside the page.
  // It is optional, so no answer at all counts as not there.
  if (await fetch("cartridge.bin", { method: "HEAD" }).then((response) => response.ok, () => false)) {
    choice.add(new Option("Local cartridge", "cartridge.bin"), 0);
    choice.selectedIndex = 0;
  }
  const label = document.getElementById("label");
  const empty = document.getElementById("empty");
  const showFilePicker = () => {
    cartridgeFile.hidden = choice.value !== "file";
    // With no cartridge, a patch of the room with the slot empty goes over the one painted there.
    empty.classList.toggle("shown", !choice.value);
    label.hidden = !choice.value;
    if (choice.value) label.src = LABELS[choice.value] ?? OTHER_LABEL;
  };
  choice.addEventListener("change", showFilePicker);
  showFilePicker();

  // Clicked with the mouse, it should not keep Enter from the console.
  const summary = document.querySelector("summary");
  summary.addEventListener("click", (event) => { if (event.detail) summary.blur(); });

  powerButton.addEventListener("click", () => {
    powerButton.blur();
    if (session) powerOff();
    else powerOn(module, sampleRate);
  });
  fullscreenButton.hidden = !document.fullscreenEnabled;
  fullscreenButton.addEventListener("click", () => {
    fullscreenButton.blur();
    tube.requestFullscreen();
  });
  powerButton.disabled = false;
  status.textContent = "Ready.";
}

main().catch((error) => { status.textContent = error.message; });
