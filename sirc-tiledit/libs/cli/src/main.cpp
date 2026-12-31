#include "pngio.hpp"
#include "tilegen.hpp"

#include <CLI/CLI.hpp>

#include <cstdlib>
#include <exception>
#include <filesystem>
#include <format>
#include <fstream>
#include <iostream>

namespace {

struct GenerateTiles {
  std::vector<std::string> images;
  std::string output;
  std::string previewDirectory;
  bool reduceColours = false;
  bool noFlip = false;
  int firstTile = 0;
};

void writeFile(const std::filesystem::path &path, const std::string &text) {
  std::ofstream file(path, std::ios::binary);
  file << text;
  file.close();
  if (!file) {
    throw std::runtime_error(
        std::format("{}: could not write the file", path.string()));
  }
}

void run(const GenerateTiles &arguments) {
  const std::filesystem::path output(arguments.output);
  if (output.extension() != ".sasm") {
    throw std::invalid_argument("the output file must end in .sasm");
  }

  std::vector<tilegen::Input> inputs;
  for (const auto &argument : arguments.images) {
    const auto spec = tilegen::parseImageSpec(argument);
    inputs.push_back({spec, tilegen::readPng(spec.path)});
  }
  const auto result = tilegen::generateTiles(
      inputs, {.name = tilegen::identifierFromPath(arguments.output),
               .reduceColours = arguments.reduceColours,
               .flip = !arguments.noFlip,
               .firstTile = arguments.firstTile});

  writeFile(output, tilegen::toAsm(result));
  writeFile(std::filesystem::path(output).replace_extension(".sinc"),
            tilegen::toInclude(result));

  if (!arguments.previewDirectory.empty()) {
    const std::filesystem::path directory(arguments.previewDirectory);
    std::filesystem::create_directories(directory);
    for (size_t i = 0; i < result.tilemaps.size(); ++i) {
      const auto preview = directory / (result.tilemaps[i].name + ".png");
      // A preview in the images' own folder would replace the original
      for (const auto &input : inputs) {
        if (std::filesystem::exists(preview) &&
            std::filesystem::equivalent(preview, input.spec.path)) {
          throw std::invalid_argument(std::format(
              "{}: the preview would overwrite an image", preview.string()));
        }
      }
      tilegen::writePng(preview.string(), tilegen::renderPreview(result, i));
    }
  }

  std::cout << std::format("{}: {} tiles, {} tilemaps, {} palettes\n",
                           output.string(),
                           result.tileWords.size() / tilegen::WORDS_PER_TILE,
                           result.tilemaps.size(), result.palettes.size());
}

} // namespace

int main(int argc, char **argv) {
  CLI::App app{"Makes SIRCLE graphics data from images", "sirc-tiledit"};
  app.set_version_flag("--version", PROJECT_VERSION_STRING);
  app.require_subcommand(1);

  auto *generate = app.add_subcommand("generate", "Make data for a program");
  generate->require_subcommand(1);
  auto *tiles = generate->add_subcommand(
      "tiles", "Background tiles, tilemaps and palettes (Mode 1)");

  GenerateTiles arguments;
  tiles
      ->add_option("images", arguments.images,
                   "image.png[:palette[:size]]. The palette is 'main' and the "
                   "size 16 unless given (4, 8 or 16)")
      ->required();
  tiles
      ->add_option("-o,--output", arguments.output,
                   "The .sasm file to write. A .sinc file of constants is "
                   "written beside it")
      ->required();
  tiles->add_flag("--reduce-colours", arguments.reduceColours,
                  "Merge colours to fit a palette, instead of failing");
  tiles
      ->add_option("--first-tile", arguments.firstTile,
                   "Number tiles from here. Above 0, tile 0 must already be "
                   "empty")
      ->check(CLI::Range(0, tilegen::MAX_TILES - 1));
  tiles->add_flag("--no-flip", arguments.noFlip,
                  "Do not reuse a tile by mirroring it");
  tiles->add_option("--preview", arguments.previewDirectory,
                    "Write PNGs of the converted result to this directory");

  CLI11_PARSE(app, argc, argv);

  try {
    run(arguments);
  } catch (const std::exception &error) {
    std::cerr << "error: " << error.what() << "\n";
    return EXIT_FAILURE;
  }
  return EXIT_SUCCESS;
}
