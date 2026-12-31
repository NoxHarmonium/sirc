#include "catch2/catch_amalgamated.hpp"

#include <generatetiles.hpp>
#include <imageloader.hpp>
#include <notimplemented.hpp>

#include <png.h>

#include <filesystem>
#include <vector>

namespace {

constexpr RgbaPixel RED = 0xFF0000FF;

std::string temporaryPng() {
  return (std::filesystem::temp_directory_path() / "sirc_generatetiles.png")
      .string();
}

std::string savePng(const RgbaPixelData &pixels) {
  const auto path = temporaryPng();
  ImageLoader::saveImageToPng(path.c_str(), pixels);
  return path;
}

} // namespace

TEST_CASE("Generates assembly for an image with transparency",
          "[generatetiles]") {
  RgbaPixelData pixels{};
  pixels[1][0] = RED;

  const auto assembly = generateTiles(savePng(pixels));

  REQUIRE_THAT(assembly, Catch::Matchers::ContainsSubstring(":tileset_0"));
  REQUIRE_THAT(assembly, Catch::Matchers::ContainsSubstring(":tilemap__0_0"));
  REQUIRE_THAT(assembly, Catch::Matchers::ContainsSubstring(":palette__0_0"));
}

TEST_CASE("Refuses what it cannot convert yet", "[generatetiles]") {
  RgbaPixelData tooManyColours{};
  for (size_t x = 1; x < 20; ++x) {
    tooManyColours[x][0] = static_cast<RgbaPixel>(x * 8) << 24 | 0xFF;
  }
  REQUIRE_THROWS_AS(generateTiles(savePng(tooManyColours)),
                    NotImplementedError);

  RgbaPixelData opaque{};
  for (auto &column : opaque) {
    column.fill(RED);
  }
  REQUIRE_THROWS_AS(generateTiles(savePng(opaque)), NotImplementedError);

  // Wider than one tilemap
  const std::vector<png_byte> wide(264UL * 8 * 4, 0);
  png_image image = {};
  image.version = PNG_IMAGE_VERSION;
  image.width = 264;
  image.height = 8;
  image.format = PNG_FORMAT_RGBA;
  REQUIRE(png_image_write_to_file(&image, temporaryPng().c_str(), 0,
                                  wide.data(), 0, nullptr) != 0);
  REQUIRE_THROWS_AS(generateTiles(temporaryPng()), NotImplementedError);

  REQUIRE_THROWS_AS(generateTiles("no such file.png"), std::runtime_error);
  std::filesystem::remove(temporaryPng());
}
