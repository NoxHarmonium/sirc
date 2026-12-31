#include "generatetiles.hpp"
#include "notimplemented.hpp"

#include <CLI/CLI.hpp>

#include <cstdlib>
#include <exception>
#include <format>
#include <fstream>
#include <iostream>
#include <string>
#include <vector>

namespace {

struct Arguments {
  std::vector<std::string> images;
  std::string output;
  std::string previewDirectory;
  bool reduceColours = false;
  int firstTile = 0;
};

void run(const Arguments &arguments) {
  // TODO: Several images, which share one set of tiles
  if (arguments.images.size() > 1) {
    throw NotImplementedError("more than one image");
  }
  const auto &image = arguments.images.front();
  // TODO: image.png[:palette[:size]]
  if (image.find(':') != std::string::npos) {
    throw NotImplementedError("choosing a palette or its size");
  }
  // TODO: --reduce-colours, --first-tile and --preview
  if (arguments.reduceColours) {
    throw NotImplementedError("--reduce-colours");
  }
  if (arguments.firstTile != 0) {
    throw NotImplementedError("--first-tile");
  }
  if (!arguments.previewDirectory.empty()) {
    throw NotImplementedError("--preview");
  }

  const auto assembly = generateTiles(image);

  // TODO: Write a .sinc file of constants beside the output
  std::ofstream file(arguments.output, std::ios::binary);
  file << ";; Warning: Exported by sirc-tiledit. Don't edit manually.\n"
       << assembly << '\n';
  file.close();
  if (!file) {
    throw std::runtime_error(
        std::format("{}: could not write the file", arguments.output));
  }
}

} // namespace

int main(int argc, char **argv) {
  CLI::App app{"Makes SIRCLE graphics data from images", "sirc-tiledit"};
  app.require_subcommand(1);
  auto *generate = app.add_subcommand("generate", "Make data for a program");
  generate->require_subcommand(1);
  auto *tiles = generate->add_subcommand(
      "tiles", "Background tiles, a tilemap and a palette (Mode 1)");

  Arguments arguments;
  tiles->add_option("images", arguments.images, "PNG, up to 256x256")
      ->required();
  tiles->add_option("-o,--output", arguments.output, "The .sasm file to write")
      ->required();
  tiles->add_flag("--reduce-colours", arguments.reduceColours,
                  "Merge colours to fit the palette (not implemented yet)");
  tiles->add_option("--first-tile", arguments.firstTile,
                    "Number tiles from here (not implemented yet)");
  tiles->add_option("--preview", arguments.previewDirectory,
                    "Write PNGs of the result here (not implemented yet)");

  CLI11_PARSE(app, argc, argv);

  try {
    run(arguments);
  } catch (const std::exception &error) {
    std::cerr << "error: " << error.what() << '\n';
    return EXIT_FAILURE;
  }
  return EXIT_SUCCESS;
}
