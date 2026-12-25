// Plays the samples the page sends, a frame's worth at a time, on the audio thread.

// How much may wait to be played, in samples, before the oldest is thrown away: the console's clock
// and the sound card's are not the same, and a backlog is heard as lag.
const LIMIT = sampleRate / 10;

class Sircle extends AudioWorkletProcessor {
  constructor() {
    super();
    this.chunks = [];
    this.at = 0; // In the first chunk
    this.waiting = 0;
    this.port.onmessage = ({ data }) => {
      this.chunks.push(data);
      this.waiting += data.length / 2;
      while (this.waiting > LIMIT && this.chunks.length > 1) {
        this.waiting -= (this.chunks.shift().length - this.at) / 2;
        this.at = 0;
      }
    };
  }

  process(_inputs, [output]) {
    const [left, right] = output;
    for (let i = 0; i < left.length && this.chunks.length; i++) {
      const chunk = this.chunks[0];
      left[i] = chunk[this.at] / 32768;
      right[i] = chunk[this.at + 1] / 32768;
      this.at += 2;
      this.waiting -= 1;
      if (this.at >= chunk.length) {
        this.chunks.shift();
        this.at = 0;
      }
    }
    return true;
  }
}

registerProcessor("sircle", Sircle);
