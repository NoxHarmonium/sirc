#include "tilegen.hpp"

#include <libsirc/libsirc.h>

#include <algorithm>
#include <cctype>
#include <filesystem>
#include <format>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <sstream>
#include <stdexcept>

namespace tilegen {
namespace {

// A tile's palette values, row by row
using Tile = std::array<uint8_t, PIXELS_PER_TILE>;
// A pixel after conversion to the chip's colour format. Empty when transparent
using Pixel = std::optional<SircColor>;

constexpr uint16_t FLIP_HORIZONTAL = 1 << 14;
constexpr uint16_t FLIP_VERTICAL = 1 << 15;
constexpr int PALETTE_SHIFT = 10;
constexpr int BITS_PER_PIXEL = 4;
constexpr int PIXELS_PER_WORD = 4;

SircColor toSircColour(const Rgba &pixel) {
  // Rounds to the nearest of the 32 levels, see
  // https://threadlocalmutex.com/?p=48
  const auto scale = [](const uint8_t c) -> unsigned int {
    return (c * 249U + 1024U) >> 11U;
  };
  return static_cast<SircColor>(scale(pixel.r) << 10U | scale(pixel.g) << 5U |
                                scale(pixel.b));
}

std::vector<Pixel> convertPixels(const Input &input) {
  const auto &spec = input.spec;
  const auto &picture = input.picture;
  if (picture.width >= 0 && picture.height >= 0 &&
      picture.pixels.size() !=
          static_cast<size_t>(picture.width) * picture.height) {
    throw std::invalid_argument(std::format(
        "{}: has {} pixels, which does not match its size of {}x{}", spec.path,
        picture.pixels.size(), picture.width, picture.height));
  }
  if (picture.width <= 0 || picture.height <= 0 ||
      picture.width % TILE_SIZE != 0 || picture.height % TILE_SIZE != 0 ||
      picture.width > MAX_IMAGE_SIZE || picture.height > MAX_IMAGE_SIZE) {
    throw std::invalid_argument(std::format(
        "{}: is {}x{}, but the width and height must be multiples of {}, up to "
        "{}",
        spec.path, picture.width, picture.height, TILE_SIZE, MAX_IMAGE_SIZE));
  }

  std::vector<Pixel> pixels;
  pixels.reserve(picture.pixels.size());
  for (size_t i = 0; i < picture.pixels.size(); ++i) {
    const auto &pixel = picture.pixels[i];
    if (pixel.a == 0) {
      pixels.emplace_back(std::nullopt);
    } else if (pixel.a == 0xFF) {
      pixels.emplace_back(toSircColour(pixel));
    } else {
      throw std::invalid_argument(std::format(
          "{}: the pixel at {},{} is partly transparent (alpha {})", spec.path,
          i % picture.width, i / picture.width, pixel.a));
    }
  }
  return pixels;
}

int channel(const SircColor colour, const int index) {
  return colour >> (10 - 5 * index) & 0x1F;
}

struct Colour {
  SircColor value;
  size_t count; // Pixels that use it
};

// The channel a set of colours varies most in, and by how much
std::pair<int, int> widestChannel(const std::vector<Colour> &box) {
  std::pair<int, int> widest{0, -1};
  for (int c = 0; c < 3; ++c) {
    const auto [low, high] =
        std::ranges::minmax(box, {}, [c](const Colour &colour) {
          return channel(colour.value, c);
        });
    const int range = channel(high.value, c) - channel(low.value, c);
    if (range > widest.second) {
      widest = {c, range};
    }
  }
  return widest;
}

SircColor average(const std::vector<Colour> &box) {
  std::array<size_t, 3> sums{};
  size_t total = 0;
  for (const auto &[value, count] : box) {
    for (int c = 0; c < 3; ++c) {
      sums[c] += static_cast<size_t>(channel(value, c)) * count;
    }
    total += count;
  }
  SircColor result = 0;
  for (const auto sum : sums) {
    result = static_cast<SircColor>(result << 5U | (sum + total / 2) / total);
  }
  return result;
}

// Median cut: splits the most varied box of colours in two until there are
// enough boxes, and maps every colour to the average of its box
std::map<SircColor, SircColor>
reduceColours(const std::map<SircColor, size_t> &counts, const size_t maximum) {
  std::vector<std::vector<Colour>> boxes(1);
  for (const auto &[value, count] : counts) {
    boxes.front().push_back({value, count});
  }

  while (boxes.size() < maximum) {
    const auto widest = std::ranges::max_element(
        boxes, {}, [](const auto &box) { return widestChannel(box).second; });
    if (widest->size() < 2) {
      break;
    }
    const int c = widestChannel(*widest).first;
    std::ranges::stable_sort(*widest, {}, [c](const Colour &colour) {
      return channel(colour.value, c);
    });
    const auto middle =
        widest->begin() + static_cast<std::ptrdiff_t>(widest->size() / 2);
    std::vector<Colour> upper(middle, widest->end());
    widest->erase(middle, widest->end());
    boxes.push_back(std::move(upper));
  }

  std::map<SircColor, SircColor> mapping;
  for (const auto &box : boxes) {
    const auto replacement = average(box);
    for (const auto &colour : box) {
      mapping[colour.value] = replacement;
    }
  }
  return mapping;
}

std::string upper(std::string text) {
  std::ranges::transform(text, text.begin(), [](const unsigned char c) {
    return static_cast<char>(std::toupper(c));
  });
  return text;
}

// Every palette named by the inputs, with its size and its number
std::vector<Palette> declarePalettes(const std::vector<Input> &inputs) {
  std::vector<Palette> palettes;
  std::vector<bool> sized;
  for (const auto &input : inputs) {
    const auto &spec = input.spec;
    auto found = std::ranges::find(palettes, spec.palette, &Palette::name);
    if (found == palettes.end()) {
      palettes.push_back({.name = spec.palette});
      sized.push_back(false);
      found = palettes.end() - 1;
    }
    if (spec.paletteSize == 0) {
      continue;
    }
    const auto index = static_cast<size_t>(found - palettes.begin());
    if (sized[index] && found->size != spec.paletteSize) {
      throw std::invalid_argument(
          std::format("palette '{}' is given two sizes, {} and {}",
                      spec.palette, found->size, spec.paletteSize));
    }
    found->size = spec.paletteSize;
    sized[index] = true;
  }

  // Constants are named in upper case, where `world` and `World` are the same
  std::map<std::string, std::string> constantNames;
  for (const auto &palette : palettes) {
    const auto [existing, added] =
        constantNames.try_emplace(upper(palette.name), palette.name);
    if (!added) {
      throw std::invalid_argument(std::format(
          "palettes '{}' and '{}' would have the same constants. Use one "
          "spelling, or two different names",
          existing->second, palette.name));
    }
  }

  std::map<int, int> countBySize;
  for (auto &palette : palettes) {
    palette.select = countBySize[palette.size]++;
    if (palette.select >= MAX_PALETTES) {
      throw std::invalid_argument(std::format(
          "more than {} palettes of {} colours", MAX_PALETTES, palette.size));
    }
  }
  return palettes;
}

// Fills in the palette's colours and returns the value each colour of its
// images is stored as
std::map<SircColor, uint8_t>
buildPalette(Palette &palette, const std::vector<Input> &inputs,
             const std::vector<std::vector<Pixel>> &pixels,
             const Options &options) {
  const auto maximum = static_cast<size_t>(palette.size - 1);
  const bool reduce =
      options.reduceColours ||
      std::ranges::any_of(inputs, [&palette](const Input &input) {
        return input.reduceColours && input.spec.palette == palette.name;
      });
  std::map<SircColor, size_t> counts;
  for (size_t i = 0; i < inputs.size(); ++i) {
    if (inputs[i].spec.palette != palette.name) {
      continue;
    }
    for (const auto &pixel : pixels[i]) {
      if (pixel) {
        ++counts[*pixel];
      }
    }
    if (counts.size() > maximum && !reduce) {
      throw std::invalid_argument(std::format(
          "{}: brings palette '{}' to {} colours, but it holds {} and "
          "transparent. Use fewer colours or --reduce-colours",
          inputs[i].spec.path, palette.name, counts.size(), maximum));
    }
  }

  std::map<SircColor, SircColor> mapping;
  if (counts.size() > maximum) {
    mapping = reduceColours(counts, maximum);
  } else {
    for (const auto &[colour, count] : counts) {
      mapping[colour] = colour;
    }
  }

  std::set<SircColor> used;
  for (const auto &[from, to] : mapping) {
    used.insert(to);
  }
  palette.colours = {TRANSPARENCY_COLOR};
  palette.colours.insert(palette.colours.end(), used.begin(), used.end());

  std::map<SircColor, uint8_t> values;
  for (const auto &[from, to] : mapping) {
    values[from] =
        static_cast<uint8_t>(std::ranges::find(palette.colours.begin() + 1,
                                               palette.colours.end(), to) -
                             palette.colours.begin());
  }
  palette.colours.resize(static_cast<size_t>(palette.size), TRANSPARENCY_COLOR);
  return values;
}

Tile flipped(const Tile &tile, const bool horizontal, const bool vertical) {
  Tile result{};
  for (int y = 0; y < TILE_SIZE; ++y) {
    for (int x = 0; x < TILE_SIZE; ++x) {
      const int fromX = horizontal ? TILE_SIZE - 1 - x : x;
      const int fromY = vertical ? TILE_SIZE - 1 - y : y;
      result[y * TILE_SIZE + x] = tile[fromY * TILE_SIZE + fromX];
    }
  }
  return result;
}

class TileSet {
public:
  TileSet(const int firstTile, const bool flip, std::vector<uint16_t> &words)
      : _next(firstTile), _flip(flip), _words(words) {
    known[Tile{}] = 0;
    if (firstTile == 0) {
      append(Tile{}); // Tile 0 is the empty tile
    }
  }

  // The tile number and flip bits of a tilemap entry showing this tile
  uint16_t entryFor(const Tile &tile) {
    for (int orientation = 0; orientation < (_flip ? 4 : 1); ++orientation) {
      const bool horizontal = (orientation & 1) != 0;
      const bool vertical = (orientation & 2) != 0;
      const auto found = known.find(flipped(tile, horizontal, vertical));
      if (found != known.end()) {
        return static_cast<uint16_t>(found->second |
                                     (horizontal ? FLIP_HORIZONTAL : 0) |
                                     (vertical ? FLIP_VERTICAL : 0));
      }
    }
    known[tile] = static_cast<uint16_t>(_next);
    return append(tile);
  }

private:
  uint16_t append(const Tile &tile) {
    if (_next >= MAX_TILES) {
      throw std::invalid_argument(std::format(
          "more than {} different tiles, which is all a tilemap can number",
          MAX_TILES));
    }
    for (int i = 0; i < PIXELS_PER_TILE; i += PIXELS_PER_WORD) {
      uint16_t word = 0;
      for (int p = 0; p < PIXELS_PER_WORD; ++p) {
        word = static_cast<uint16_t>(word << BITS_PER_PIXEL | tile[i + p]);
      }
      _words.push_back(word);
    }
    return static_cast<uint16_t>(_next++);
  }

  std::map<Tile, uint16_t> known;
  int _next;
  bool _flip;
  std::vector<uint16_t> &_words;
};

std::vector<int> paletteSizes(const Result &result) {
  std::set<int, std::greater<>> sizes;
  for (const auto &palette : result.palettes) {
    sizes.insert(palette.size);
  }
  return {sizes.begin(), sizes.end()};
}

// The palettes of one size, in selection order
std::vector<SircColor> paletteBlock(const Result &result, const int size) {
  std::vector<SircColor> block;
  for (const auto &palette : result.palettes) {
    if (palette.size == size) {
      block.insert(block.end(), palette.colours.begin(), palette.colours.end());
    }
  }
  return block;
}

} // namespace

ImageSpec parseImageSpec(const std::string &argument) {
  std::vector<std::string> parts;
  std::stringstream stream(argument);
  for (std::string part; std::getline(stream, part, ':');) {
    parts.push_back(part);
  }
  const auto malformed = [&argument](const std::string &why) {
    return std::invalid_argument(std::format(
        "'{}': {}. Expected image.png[:palette[:size]]", argument, why));
  };
  if (parts.empty() || parts.size() > 3 || parts.front().empty() ||
      argument.ends_with(':')) {
    throw malformed("not an image");
  }

  ImageSpec spec{.path = parts[0]};
  if (parts.size() > 1) {
    spec.palette = parts[1];
    const bool valid =
        !spec.palette.empty() &&
        std::isalpha(static_cast<unsigned char>(spec.palette.front())) != 0 &&
        std::ranges::all_of(spec.palette, [](const unsigned char c) {
          return std::isalnum(c) != 0 || c == '_';
        });
    if (!valid) {
      throw malformed("a palette name is a letter, then letters, digits or _");
    }
  }
  if (parts.size() > 2) {
    if (parts[2] != "4" && parts[2] != "8" && parts[2] != "16") {
      throw malformed("the palette size is 4, 8 or 16");
    }
    spec.paletteSize = std::stoi(parts[2]);
  }
  return spec;
}

std::string identifierFromPath(const std::string &path) {
  auto name = std::filesystem::path(path).stem().string();
  std::ranges::transform(name, name.begin(), [](const unsigned char c) {
    return static_cast<char>(std::isalnum(c) != 0 ? std::tolower(c) : '_');
  });
  if (name.empty() ||
      std::isalpha(static_cast<unsigned char>(name.front())) == 0) {
    throw std::invalid_argument(std::format(
        "{}: labels come from the file name, so it must start with a letter",
        path));
  }
  return name;
}

Result generateTiles(const std::vector<Input> &inputs, const Options &options) {
  if (inputs.empty()) {
    throw std::invalid_argument("no images");
  }
  if (options.firstTile < 0 || options.firstTile >= MAX_TILES) {
    throw std::invalid_argument(
        std::format("the first tile must be 0 to {}", MAX_TILES - 1));
  }

  Result result{.name = options.name, .firstTile = options.firstTile};
  std::vector<std::vector<Pixel>> pixels;
  std::set<std::string> names;
  for (const auto &input : inputs) {
    pixels.push_back(convertPixels(input));
    if (!names.insert(identifierFromPath(input.spec.path)).second) {
      throw std::invalid_argument(
          std::format("{}: two images would both be labelled '{}_map'",
                      input.spec.path, identifierFromPath(input.spec.path)));
    }
  }

  result.palettes = declarePalettes(inputs);
  std::map<std::string, std::pair<size_t, std::map<SircColor, uint8_t>>> values;
  for (size_t i = 0; i < result.palettes.size(); ++i) {
    auto &palette = result.palettes[i];
    values[palette.name] = {i, buildPalette(palette, inputs, pixels, options)};
  }

  TileSet tiles(options.firstTile, options.flip, result.tileWords);
  for (size_t i = 0; i < inputs.size(); ++i) {
    const auto &spec = inputs[i].spec;
    const auto &picture = inputs[i].picture;
    const auto &[paletteIndex, valueOf] = values.at(spec.palette);
    const auto select = result.palettes[paletteIndex].select;
    Tilemap map{.name = identifierFromPath(spec.path),
                .width = picture.width,
                .height = picture.height,
                .palette = paletteIndex};

    for (int ty = 0; ty < picture.height / TILE_SIZE; ++ty) {
      for (int tx = 0; tx < picture.width / TILE_SIZE; ++tx) {
        Tile tile{};
        for (int p = 0; p < PIXELS_PER_TILE; ++p) {
          const int x = tx * TILE_SIZE + p % TILE_SIZE;
          const int y = ty * TILE_SIZE + p / TILE_SIZE;
          const auto &pixel = pixels[i][y * picture.width + x];
          tile[p] = pixel ? valueOf.at(*pixel) : 0;
        }
        const auto entry = tiles.entryFor(tile);
        // Empty entries stay all zero, so that blank space is the same in
        // every map
        map.entries[ty * MAP_SIZE + tx] =
            entry == 0 ? 0
                       : static_cast<uint16_t>(entry | select << PALETTE_SHIFT);
      }
    }
    result.tilemaps.push_back(map);
  }

  if (result.tileWords.empty()) {
    throw std::invalid_argument("the images are blank: there are no new tiles");
  }
  return result;
}

std::string toAsm(const Result &result) {
  // libsirc takes C strings, so keep them alive until it has printed them
  std::vector<std::unique_ptr<std::string>> strings;
  const auto keep = [&strings](std::string text) {
    strings.push_back(std::make_unique<std::string>(std::move(text)));
    return strings.back()->c_str();
  };

  const libsirc::CTileSet tileset = {
      .label = keep(result.name + "_tiles"),
      .comment = keep(std::format(
          "Tiles {} to {}", result.firstTile,
          result.firstTile + result.tileWords.size() / WORDS_PER_TILE - 1)),
      .data = result.tileWords.data(),
      .data_len = result.tileWords.size()};

  std::vector<libsirc::CTilemap> maps;
  for (const auto &map : result.tilemaps) {
    libsirc::CTilemap output = {
        .label = keep(map.name + "_map"),
        .comment =
            keep(std::format("{}: {}x{}, palette '{}'", map.name, map.width,
                             map.height, result.palettes[map.palette].name)),
        .data = {}};
    std::ranges::copy(map.entries, std::begin(output.data));
    maps.push_back(output);
  }

  std::vector<std::vector<SircColor>> blocks;
  for (const int size : paletteSizes(result)) {
    blocks.push_back(paletteBlock(result, size));
  }
  std::vector<libsirc::CPalette> palettes;
  for (size_t i = 0; i < blocks.size(); ++i) {
    const int size = paletteSizes(result)[i];
    palettes.push_back(
        {.label = keep(std::format("{}_palettes_{}", result.name, size)),
         .comment = keep(std::format("Palettes of {} colours", size)),
         .data = blocks[i].data(),
         .data_len = blocks[i].size()});
  }

  const libsirc::CTilemapExport data = {
      .tilesets_comment = keep(
          "Written by sirc-tiledit. Do not edit: change the images instead"),
      .tilesets = &tileset,
      .tilesets_len = 1,
      .tilemaps_comment = keep("Tilemaps"),
      .tilemaps = maps.data(),
      .tilemaps_len = maps.size(),
      .palettes_comment = keep("Palettes"),
      .palettes = palettes.data(),
      .palettes_len = palettes.size()};

  char *text = libsirc::tilemap_to_str(data);
  if (text == nullptr) {
    throw std::runtime_error("failed to generate assembly code");
  }
  std::string output = text;
  libsirc::free_str(text);
  return output + "\n";
}

std::string toInclude(const Result &result) {
  const auto prefix = upper(result.name);
  std::stringstream out;
  const auto constant = [&out](const std::string &name, const size_t value) {
    out << std::format(".EQU ${} #{}\n", name, value);
  };
  out << "; Written by sirc-tiledit. Do not edit: change the images instead\n";
  constant(prefix + "_FIRST_TILE", static_cast<size_t>(result.firstTile));
  constant(prefix + "_TILE_WORDS", result.tileWords.size());
  constant(prefix + "_MAP_WORDS", static_cast<size_t>(MAP_SIZE * MAP_SIZE));
  for (const int size : paletteSizes(result)) {
    constant(std::format("{}_PALETTES_{}_WORDS", prefix, size),
             paletteBlock(result, size).size());
  }
  for (const auto &palette : result.palettes) {
    // The layer's SIZE field: 0, 1 and 2 for 4, 8 and 16 colours
    const size_t field = palette.size == 4 ? 0 : (palette.size == 8 ? 1 : 2);
    const auto name = std::format("{}_{}_PALETTE", prefix, upper(palette.name));
    constant(name + "_SELECT", static_cast<size_t>(palette.select));
    constant(name + "_SIZE", field);
  }
  return out.str();
}

Picture renderPreview(const Result &result, const size_t tilemapIndex) {
  const auto &map = result.tilemaps.at(tilemapIndex);
  const auto &palette = result.palettes.at(map.palette);
  Picture picture{
      .width = map.width,
      .height = map.height,
      .pixels = std::vector<Rgba>(static_cast<size_t>(map.width) * map.height)};

  for (int y = 0; y < map.height; ++y) {
    for (int x = 0; x < map.width; ++x) {
      const auto entry =
          map.entries[(y / TILE_SIZE) * MAP_SIZE + x / TILE_SIZE];
      const int tile = entry & (MAX_TILES - 1);
      if (tile < result.firstTile) {
        continue; // The empty tile, when it belongs to somebody else
      }
      int px = x % TILE_SIZE;
      int py = y % TILE_SIZE;
      px = (entry & FLIP_HORIZONTAL) != 0 ? TILE_SIZE - 1 - px : px;
      py = (entry & FLIP_VERTICAL) != 0 ? TILE_SIZE - 1 - py : py;
      const auto word =
          result.tileWords[(tile - result.firstTile) * WORDS_PER_TILE + py * 2 +
                           px / PIXELS_PER_WORD];
      const int value = word >> (BITS_PER_PIXEL *
                                 (PIXELS_PER_WORD - 1 - px % PIXELS_PER_WORD)) &
                        0xF;
      if (value == 0) {
        continue;
      }
      const auto colour = palette.colours.at(value);
      const auto expand = [](const int c) {
        return static_cast<uint8_t>((c * 527 + 23) >> 6);
      };
      picture.pixels[y * map.width + x] = {expand(channel(colour, 0)),
                                           expand(channel(colour, 1)),
                                           expand(channel(colour, 2)), 0xFF};
    }
  }
  return picture;
}

} // namespace tilegen
