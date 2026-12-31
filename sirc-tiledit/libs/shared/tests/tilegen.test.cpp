#include "catch2/catch_amalgamated.hpp"

#include <png.h>
#include <pngio.hpp>
#include <tilegen.hpp>

#include <filesystem>
#include <fstream>
#include <stdexcept>

using Catch::Matchers::ContainsSubstring;
using tilegen::Input;
using tilegen::Picture;
using tilegen::Rgba;

namespace {

constexpr Rgba CLEAR{0, 0, 0, 0};
constexpr Rgba BLACK{0, 0, 0, 255};
constexpr Rgba RED{255, 0, 0, 255};
constexpr Rgba BLUE{0, 0, 255, 255};

Picture blank(const int width, const int height, const Rgba fill = CLEAR) {
  return {.width = width,
          .height = height,
          .pixels =
              std::vector<Rgba>(static_cast<size_t>(width) * height, fill)};
}

void set(Picture &picture, const int x, const int y, const Rgba colour) {
  picture.pixels[y * picture.width + x] = colour;
}

Input input(const std::string &argument, Picture picture) {
  return {tilegen::parseImageSpec(argument), std::move(picture)};
}

tilegen::Result generate(const std::vector<Input> &inputs,
                         tilegen::Options options = {}) {
  options.name = "art";
  return tilegen::generateTiles(inputs, options);
}

// A tile with a different shape in each corner direction
Picture corner() {
  auto picture = blank(8, 8);
  set(picture, 0, 0, RED);
  set(picture, 1, 0, BLUE);
  set(picture, 0, 1, BLACK);
  return picture;
}

} // namespace

TEST_CASE("Opaque black stays a colour of its own", "[tilegen]") {
  const auto result = generate({input("a.png", blank(8, 8, BLACK))});

  REQUIRE(result.palettes[0].colours[1] == 0);
  REQUIRE(result.tileWords.size() == 32);
  REQUIRE(result.tileWords[16] == 0x1111);
  REQUIRE(tilegen::renderPreview(result, 0).pixels[0] == BLACK);
}

TEST_CASE("Tile 0 is empty and the leftmost pixel is in the high bits",
          "[tilegen]") {
  const auto result = generate({input("a.png", corner())});

  REQUIRE(
      std::vector(result.tileWords.begin(), result.tileWords.begin() + 16) ==
      std::vector<uint16_t>(16, 0));
  // Palette order is by colour value: black, blue, red
  REQUIRE(result.tileWords[16] == 0x3200);
  REQUIRE(result.tileWords[18] == 0x1000);
  REQUIRE(result.tilemaps[0].entries[0] == 1);
  REQUIRE(result.tilemaps[0].entries[1] == 0);
}

TEST_CASE("Mirrored tiles are stored once", "[tilegen]") {
  auto picture = blank(16, 8);
  for (const auto &[x, y, colour] :
       {std::tuple{0, 0, RED}, {1, 0, BLUE}, {15, 0, RED}, {14, 0, BLUE}}) {
    set(picture, x, y, colour);
  }

  const auto mirrored = generate({input("a.png", picture)});
  REQUIRE(mirrored.tileWords.size() == 32);
  REQUIRE(mirrored.tilemaps[0].entries[1] == (1 | 1 << 14));
  REQUIRE(tilegen::renderPreview(mirrored, 0).pixels == picture.pixels);

  const auto plain = generate({input("a.png", picture)}, {.flip = false});
  REQUIRE(plain.tileWords.size() == 48);
}

TEST_CASE("Each palette has its number in the entries of its tilemaps",
          "[tilegen]") {
  const auto result = generate({input("a.png:world", blank(8, 8, RED)),
                                input("b.png:hud", blank(8, 8, BLUE)),
                                input("c.png:text:4", blank(8, 8, BLUE))});

  REQUIRE(result.tilemaps[0].entries[0] == 1);
  REQUIRE(result.tilemaps[1].entries[0] == (1 | 1 << 10));
  // The only palette of 4 colours is number 0 of its own block
  REQUIRE(result.tilemaps[2].entries[0] == 1);
  REQUIRE(result.palettes[2].colours.size() == 4);

  const auto constants = tilegen::toInclude(result);
  REQUIRE_THAT(constants,
               ContainsSubstring(".EQU $ART_HUD_PALETTE_SELECT #1\n"));
  REQUIRE_THAT(constants,
               ContainsSubstring(".EQU $ART_TEXT_PALETTE_SIZE #0\n"));
  REQUIRE_THAT(constants,
               ContainsSubstring(".EQU $ART_PALETTES_16_WORDS #32\n"));
  REQUIRE_THAT(tilegen::toAsm(result), ContainsSubstring(":art_palettes_4"));
}

TEST_CASE("Too many colours is an error unless they are to be reduced",
          "[tilegen]") {
  auto picture = blank(8, 8);
  for (int i = 0; i < 20; ++i) {
    set(picture, i % 8, i / 8, {static_cast<uint8_t>(i * 12), 0, 0, 255});
  }

  REQUIRE_THROWS_WITH(generate({input("a.png", picture)}),
                      ContainsSubstring("a.png") &&
                          ContainsSubstring("20 colours"));

  const auto reduced =
      generate({input("a.png:main:4", picture)}, {.reduceColours = true});
  REQUIRE(reduced.palettes[0].colours.size() == 4);
  const auto preview = tilegen::renderPreview(reduced, 0);
  REQUIRE(preview.pixels[0].a == 255);
  REQUIRE(preview.pixels[20] == CLEAR);
}

TEST_CASE("Rejects what the chip cannot show", "[tilegen]") {
  auto faded = blank(8, 8);
  set(faded, 3, 2, {255, 0, 0, 128});

  REQUIRE_THROWS_WITH(generate({input("a.png", faded)}),
                      ContainsSubstring("3,2"));
  REQUIRE_THROWS_AS(generate({input("a.png", blank(12, 8, RED))}),
                    std::invalid_argument);
  REQUIRE_THROWS_AS(generate({input("a.png", blank(264, 8, RED))}),
                    std::invalid_argument);
  REQUIRE_THROWS_AS(generate({input("a.png:p:4", blank(8, 8, RED)),
                              input("b.png:p:8", blank(8, 8, RED))}),
                    std::invalid_argument);
  REQUIRE_THROWS_AS(generate({input("x/a.png", blank(8, 8, RED)),
                              input("y/a.png", blank(8, 8, RED))}),
                    std::invalid_argument);
  for (const auto *argument :
       {"", ":p", "a.png:", "a.png:1p", "a.png:p:5", "a.png:p:4:x"}) {
    REQUIRE_THROWS_AS(tilegen::parseImageSpec(argument), std::invalid_argument);
  }
}

TEST_CASE("Tiles can be numbered from a later one", "[tilegen]") {
  auto picture = blank(16, 8);
  set(picture, 0, 0, RED);

  const auto result = generate({input("a.png", picture)}, {.firstTile = 100});

  REQUIRE(result.tileWords.size() == 16);
  REQUIRE(result.tilemaps[0].entries[0] == 100);
  REQUIRE(result.tilemaps[0].entries[1] == 0);
  REQUIRE(tilegen::renderPreview(result, 0).pixels == picture.pixels);
}

TEST_CASE("A PNG converts to a picture that matches it", "[tilegen]") {
  auto picture = blank(64, 32);
  for (int y = 0; y < 32; ++y) {
    for (int x = 0; x < 64; ++x) {
      if ((x * 7 + y * 3) % 5 != 0) {
        set(picture, x, y, (x / 3 + y) % 2 == 0 ? RED : BLACK);
      }
    }
  }
  const auto path =
      (std::filesystem::temp_directory_path() / "sirc_tilegen_test.png")
          .string();
  tilegen::writePng(path, picture);

  const auto result = generate({input(path, tilegen::readPng(path))});

  REQUIRE(tilegen::renderPreview(result, 0).pixels == picture.pixels);
  REQUIRE(tilegen::toAsm(result) ==
          tilegen::toAsm(generate({input(path, picture)})));
  std::filesystem::remove(path);
}

TEST_CASE("Palette names that differ only in case are refused", "[tilegen]") {
  REQUIRE_THROWS_WITH(generate({input("a.png:world", blank(8, 8, RED)),
                                input("b.png:World", blank(8, 8, RED))}),
                      ContainsSubstring("'world' and 'World'"));
}

TEST_CASE("A picture must hold as many pixels as its size says", "[tilegen]") {
  auto picture = blank(8, 8, RED);
  picture.pixels.pop_back();

  REQUIRE_THROWS_WITH(generate({input("a.png", picture)}),
                      ContainsSubstring("63 pixels"));
}

TEST_CASE("The alpha of a 16 bit PNG is checked at full precision",
          "[tilegen]") {
  const auto path =
      (std::filesystem::temp_directory_path() / "sirc_tilegen_deep.png")
          .string();
  const auto write = [&path](const uint16_t alpha) {
    std::vector<uint16_t> samples;
    for (int i = 0; i < 64; ++i) {
      samples.insert(samples.end(), {0, 0, 0, alpha});
    }
    png_image image = {};
    image.version = PNG_IMAGE_VERSION;
    image.width = 8;
    image.height = 8;
    image.format = PNG_FORMAT_LINEAR_RGB_ALPHA;
    REQUIRE(png_image_write_to_file(&image, path.c_str(), 0, samples.data(), 0,
                                    nullptr) != 0);
  };

  for (const uint16_t alpha : {1, 32767, 65534}) {
    write(alpha);
    REQUIRE_THROWS_WITH(tilegen::readPng(path),
                        ContainsSubstring("partly transparent"));
  }
  write(0);
  REQUIRE(tilegen::readPng(path).pixels[0].a == 0);
  write(65535);
  REQUIRE(tilegen::readPng(path).pixels[0].a == 255);
  std::filesystem::remove(path);
}

TEST_CASE("A failed write leaves the earlier output alone", "[tilegen]") {
  const auto directory =
      std::filesystem::temp_directory_path() / "sirc_tilegen_outputs";
  std::filesystem::remove_all(directory);
  std::filesystem::create_directories(directory);
  const auto image = (directory / "a.png").string();
  const auto output = directory / "art.sasm";
  tilegen::writePng(image, blank(8, 8, RED));
  const std::vector inputs{input(image, blank(8, 8, RED))};
  const auto result = generate(inputs);
  const auto read = [&output] {
    std::string text;
    std::getline(std::ifstream(output), text, '\0');
    return text;
  };
  std::ofstream(output) << "old";

  // A preview over its own image
  REQUIRE_THROWS_AS(tilegen::writeOutputs(result, inputs, output.string(),
                                          directory.string()),
                    std::invalid_argument);
  REQUIRE(read() == "old");

  // A .sinc file that cannot be written
  std::filesystem::create_directories(directory / "art.sinc");
  REQUIRE_THROWS_AS(tilegen::writeOutputs(result, inputs, output.string()),
                    std::runtime_error);
  REQUIRE(read() == "old");

  std::filesystem::remove(directory / "art.sinc");
  tilegen::writeOutputs(result, inputs, output.string(),
                        (directory / "preview").string());
  REQUIRE(read() == tilegen::toAsm(result));
  REQUIRE(std::filesystem::exists(directory / "preview" / "a.png"));
  for (const auto &entry :
       std::filesystem::recursive_directory_iterator(directory)) {
    REQUIRE(entry.path().extension() != ".tmp");
  }
  std::filesystem::remove_all(directory);
}
