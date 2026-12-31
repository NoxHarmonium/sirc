#include "generatetiles.hpp"

#include "imageexporter.hpp"
#include "imageloader.hpp"
#include "mediancutquantizer.hpp"
#include "notimplemented.hpp"
#include "rgbaadapter.hpp"

#include <algorithm>
#include <filesystem>
#include <format>

std::string generateTiles(const std::string &imagePath) {
  const auto pixels = ImageLoader::loadImageFromPng(imagePath.c_str());
  const auto image = RgbaAdapter::rgbaToSircImage(pixels);
  const auto &palette = *image.palette;

  // 4bpp tiles can address 16 colours, and one of them is transparent
  constexpr auto maxColours = static_cast<size_t>(PaletteReductionBpp::FourBpp);
  if (palette.size() > maxColours) {
    // TODO: Reduce the colours. The quantizer has to leave the transparent
    // colour out of the median cut first, or dark colours disappear with it
    throw NotImplementedError(std::format(
        "{} has {} colours including transparency, and reducing them to {} is "
        "not supported",
        imagePath, palette.size(), maxColours));
  }
  if (std::ranges::find(palette, TRANSPARENCY_COLOR) == palette.end()) {
    // TODO: Add the transparent colour to the palette instead of letting the
    // quantizer replace the darkest colour with it
    throw NotImplementedError(std::format(
        "{} has no transparent or black pixel, and its darkest colour would "
        "become transparent",
        imagePath));
  }

  // Puts the transparent colour first in the palette
  const auto quantizer = MedianCutQuantizer();
  const auto quantized =
      quantizer.quantize(image, PaletteReductionBpp::FourBpp);

  const auto name = std::filesystem::path(imagePath).filename().string();
  return ImageExporter::exportToAsm({{quantized.palette, {{name, quantized}}}});
}
