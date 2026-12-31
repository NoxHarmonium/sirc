#include "pngio.hpp"
#include "tilegen.hpp"

#include <CLI/CLI.hpp>

#include <cstdlib>
#include <exception>
#include <format>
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

void run(const GenerateTiles &arguments) {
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

  tilegen::writeOutputs(result, inputs, arguments.output,
                        arguments.previewDirectory);

  std::cout << std::format("{}: {} tiles, {} tilemaps, {} palettes\n",
                           arguments.output,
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
