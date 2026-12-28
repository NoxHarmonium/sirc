"""Fills in CHECK_LENGTH and CRC32 in a linked cartridge's header (SIRCLE system manual, "The CRC")."""

import sys

CHECK_LENGTH = 0x0206 * 2  # Byte offsets
CRC = 0x0208 * 2
CHECKED_WORDS = 0x10000  # The ROM checks no more than this


def crc32(data):
    """CRC-32/BZIP2."""
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04C11DB7 if crc & 0x80000000 else 0)) & 0xFFFFFFFF
    return crc ^ 0xFFFFFFFF


def main(path):
    with open(path, "rb") as file:
        data = bytearray(file.read())
    data[CHECK_LENGTH : CHECK_LENGTH + 4] = (len(data) // 2).to_bytes(4, "big")
    data[CRC : CRC + 4] = bytes(4)
    data[CRC : CRC + 4] = crc32(data[: CHECKED_WORDS * 2]).to_bytes(4, "big")
    with open(path, "wb") as file:
        file.write(data)


if __name__ == "__main__":
    main(sys.argv[1])
