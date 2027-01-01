// Runs the built sirc-tiledit program, whose path meson passes in SIRC_TILEDIT

#include "catch2/catch_amalgamated.hpp"

#include <imageloader.hpp>

#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <string>

namespace {

const auto directory = std::filesystem::temp_directory_path() / "sirc_cli_test";

struct Result {
  bool succeeded;
  std::string errors;
};

std::string readFile(const std::filesystem::path &path) {
  std::ifstream file(path, std::ios::binary);
  return {std::istreambuf_iterator<char>(file), {}};
}

std::string quote(const std::filesystem::path &path) {
  return "\"" + path.string() + "\"";
}

Result runTiledit(const std::string &arguments) {
  const char *program = std::getenv("SIRC_TILEDIT");
  REQUIRE(program != nullptr);

  const auto errors = directory / "errors.txt";
  const auto command = quote(program) + " " + arguments + " 2>" + quote(errors);
  const auto status = std::system(command.c_str());
  return {status == 0, readFile(errors)};
}

std::filesystem::path saveImage() {
  std::filesystem::create_directories(directory);
  const auto path = directory / "image.png";
  RgbaPixelData pixels{};
  pixels[1][0] = 0xFF0000FF;
  ImageLoader::saveImageToPng(path.string().c_str(), pixels);
  return path;
}

} // namespace

TEST_CASE("generate tiles writes an assembly file", "[cli]") {
  const auto image = saveImage();
  const auto output = directory / "tiles.sasm";
  std::filesystem::remove(output);

  const auto result =
      runTiledit("generate tiles " + quote(image) + " -o " + quote(output));

  REQUIRE(result.succeeded);
  REQUIRE(result.errors.empty());
  const auto assembly = readFile(output);
  REQUIRE_THAT(assembly, Catch::Matchers::StartsWith(";; Warning:"));
  REQUIRE_THAT(assembly, Catch::Matchers::ContainsSubstring(":tileset_0"));
}

TEST_CASE("generate tiles refuses what is not implemented", "[cli]") {
  const auto image = quote(saveImage());
  const auto output = directory / "refused.sasm";
  std::filesystem::remove(output);

  const auto arguments = GENERATE_COPY(
      image + " " + image, image + ":1", image + " --reduce-colours",
      image + " --first-tile 1", image + " --preview previews");

  const auto result =
      runTiledit("generate tiles " + arguments + " -o " + quote(output));

  REQUIRE_FALSE(result.succeeded);
  REQUIRE_THAT(result.errors,
               Catch::Matchers::ContainsSubstring("not implemented yet"));
  REQUIRE_FALSE(std::filesystem::exists(output));
}

TEST_CASE("generate tiles reports a file it cannot write", "[cli]") {
  const auto image = saveImage();
  const auto output = directory / "no such directory" / "tiles.sasm";

  const auto result =
      runTiledit("generate tiles " + quote(image) + " -o " + quote(output));

  REQUIRE_FALSE(result.succeeded);
  REQUIRE_THAT(result.errors,
               Catch::Matchers::ContainsSubstring("could not write the file"));
}

TEST_CASE("A missing argument is an error", "[cli]") {
  std::filesystem::create_directories(directory);

  REQUIRE_FALSE(runTiledit("generate tiles").succeeded);
}
