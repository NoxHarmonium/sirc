#ifndef SIRC_TILEDIT_TILEGEN_HPP
#define SIRC_TILEDIT_TILEGEN_HPP

#include "sircimage.hpp"

#include <array>
#include <cstdint>
#include <string>
#include <vector>

// Turns pictures into Mode 1 background data: 4 bit 8x8 tiles, 32x32 tilemaps
// and palettes (SIRCADA reference manual, chapter 5).
namespace tilegen {

constexpr int TILE_SIZE = 8;
constexpr int PIXELS_PER_TILE = TILE_SIZE * TILE_SIZE;
constexpr int WORDS_PER_TILE = 16;
constexpr int MAP_SIZE = 32;
constexpr int MAX_TILES = 1024;
constexpr int MAX_PALETTES = 8;
constexpr int MAX_IMAGE_SIZE = MAP_SIZE * TILE_SIZE;

struct Rgba {
  uint8_t r = 0;
  uint8_t g = 0;
  uint8_t b = 0;
  uint8_t a = 0;
  bool operator==(const Rgba &) const = default;
};

struct Picture {
  int width = 0;
  int height = 0;
  std::vector<Rgba> pixels{}; // Row by row
};

// An image argument: path[:palette[:size]]
struct ImageSpec {
  std::string path{};
  std::string palette = "main";
  int paletteSize = 0; // 0 when the argument does not give one
};

struct Input {
  ImageSpec spec{};
  Picture picture{};
  bool reduceColours = false; // For this image's palette, see Options
};

struct Options {
  std::string name{}; // Prefix of the labels and constants, e.g. "art"
  bool reduceColours = false;
  bool flip = true;
  int firstTile = 0;
};

struct Palette {
  std::string name{};
  int size = 16;
  int select = 0; // Number within the block of palettes of the same size
  std::vector<SircColor>
      colours{}; // Always `size` long. Entry 0 is transparent
};

struct Tilemap {
  std::string name{};
  std::array<uint16_t, static_cast<size_t>(MAP_SIZE *MAP_SIZE)> entries{};
  int width = 0; // Size of the picture in pixels
  int height = 0;
  size_t palette = 0; // Index into Result::palettes
};

struct Result {
  std::string name{};
  int firstTile = 0;
  std::vector<uint16_t> tileWords{}; // Tiles firstTile onwards
  std::vector<Tilemap> tilemaps{};
  std::vector<Palette> palettes{};
};

// Throws std::invalid_argument on a malformed argument
ImageSpec parseImageSpec(const std::string &argument);

// The label or name made from a file name: lower case letters, digits and
// underscores
std::string identifierFromPath(const std::string &path);

// Throws std::invalid_argument, with a message for the user, if the pictures
// cannot be converted
Result generateTiles(const std::vector<Input> &inputs, const Options &options);

// The data file (.sasm) and the constants file (.sinc)
std::string toAsm(const Result &result);
std::string toInclude(const Result &result);

// Writes the .sasm file, the .sinc file beside it and, if a directory is given,
// the previews. Nothing is replaced unless everything could be written, and the
// .sasm file is replaced last, so that a build tool sees a failure again.
// Throws std::invalid_argument or std::runtime_error
void writeOutputs(const Result &result, const std::vector<Input> &inputs,
                  const std::string &asmPath,
                  const std::string &previewDirectory = "");

// The converted picture, decoded back from the tile data
Picture renderPreview(const Result &result, size_t tilemapIndex);

} // namespace tilegen

#endif // SIRC_TILEDIT_TILEGEN_HPP
