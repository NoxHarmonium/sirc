# audio-sequence

SIRCAS, the sound chip, driven by the CPU through the real bus.

1. The DMA unit (`DMAT`) copies a 40-word image from the cartridge into the start of the chip's memory window
   (`0x0080_8000`): a four-word sequence, an instrument record, a pitch table and an eight-byte sample.
2. The program reads the window back and compares every word with the cartridge.
3. It starts voice 0's sequence (a tick every four samples) with the completion interrupt on. The sequence plays a
   note, waits two ticks and ends on its third pass, which sets `SEQ_DONE` and asserts `IRQ3`.
4. The `IRQ3` handler reads `STATUS`, clears the flag by writing a 1 to it, and returns. A handler that did not clear
   the flag would be entered again.

The wait is bounded, so a chip that never interrupts fails the check and does not hang it. The register dump says what
happened; the expected values are explained at the top of `audio-sequence.sasm`.

Run it with `make check`. It needs `--enable-audio` and the DMA coprocessor (`--optional-coprocessors dma`), which the
Makefile passes.

The run also captures the chip's output with `--audio-wav`, and `make check` compares it byte for byte with
`audio-sequence.wav-expected`: 119 sample periods at 31,960 Hz, the note in the middle.
