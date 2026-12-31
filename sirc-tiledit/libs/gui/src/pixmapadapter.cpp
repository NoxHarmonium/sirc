#include "pixmapadapter.hpp"

tilegen::Picture PixmapAdapter::pictureFromImage(const QImage &image) {
  tilegen::Picture picture{
      .width = image.width(), .height = image.height(), .pixels = {}};
  picture.pixels.reserve(static_cast<size_t>(image.width()) * image.height());
  for (int y = 0; y < image.height(); y++) {
    for (int x = 0; x < image.width(); x++) {
      const auto pixel = image.pixelColor(x, y);
      picture.pixels.push_back({.r = static_cast<uint8_t>(pixel.red()),
                                .g = static_cast<uint8_t>(pixel.green()),
                                .b = static_cast<uint8_t>(pixel.blue()),
                                .a = static_cast<uint8_t>(pixel.alpha())});
    }
  }
  return picture;
}

QImage PixmapAdapter::imageFromPicture(const tilegen::Picture &picture) {
  auto image = QImage(picture.width, picture.height, QImage::Format_ARGB32);
  for (int y = 0; y < picture.height; y++) {
    for (int x = 0; x < picture.width; x++) {
      const auto &pixel = picture.pixels[y * picture.width + x];
      image.setPixelColor(x, y, QColor(pixel.r, pixel.g, pixel.b, pixel.a));
    }
  }
  return image;
}

QColor PixmapAdapter::colorFromSircColor(const SircColor sircColor) {
  const auto expand = [sircColor](const unsigned int shift) {
    return static_cast<int>(
        (((static_cast<unsigned int>(sircColor) >> shift) & 0x1FU) * 527U +
         23U) >>
        6U);
  };
  return {expand(10), expand(5), expand(0)};
}
