#ifndef GENERATETILES_HPP
#define GENERATETILES_HPP

#include <string>

// Turns one PNG into the assembly for its tiles, tilemap and palette
[[nodiscard]] std::string generateTiles(const std::string &imagePath);

#endif // GENERATETILES_HPP
