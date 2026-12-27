# CRC report through a supervisor monitor

Run `make clean check`.

The program computes a CRC-16/XMODEM checksum (polynomial `0x1021`, initial value `0x0000`, no reflection, no final
XOR) over a buffer holding the bytes `0x00` to `0x0F`, and converts it to decimal ASCII. It runs in protected mode,
so it cannot reach the `report_file` segment itself. It writes each digit through a software exception to the
supervisor-mode routine in `monitor.sasm`.

The check expects `"20797"`, one digit per word, in the first five words of `report_file.bin`. The checksum
(`0x513D`) was worked out separately in Python from the parameters above, not taken from the program's output.
