# Controller read

Reads both controller ports in the manual's 48 accesses and leaves the two frames in `r1` (port 1) and
`r2` (port 2), with the switches inverted so that 1 means pressed.

`--pad1` and `--pad2` plug a standard pad into a port and hold its switches down, so no window is needed.
The value is the hexadecimal switch bits of the frame: `800` Up, `400` Down, `200` Left, `100` Right, `080`
A, `040` B, `020` C, `010` D, `008` Select, `004` Start, `002` Y, `001` X. Without the option a port is
empty and its frame reads all ones.

`make check` runs it with Up and A held on port 1 and Start on port 2, which gives `r1 = 0x1880` and
`r2 = 0x1004`.
