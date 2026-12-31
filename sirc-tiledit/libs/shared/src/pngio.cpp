#include "pngio.hpp"

#include <png.h>

#include <format>
#include <stdexcept>

namespace tilegen {

static_assert(sizeof(Rgba) == 4, "libpng reads straight into the pixels");

Picture readPng(const std::string &path) {
  png_image image = {};
  image.version = PNG_IMAGE_VERSION;
  if (png_image_begin_read_from_file(&image, path.c_str()) == 0) {
    throw std::runtime_error(
        std::format("{}: {}", path, static_cast<const char *>(image.message)));
  }

  // Refuse before allocating: a PNG header can claim any size
  if (image.width > MAX_IMAGE_SIZE || image.height > MAX_IMAGE_SIZE) {
    const auto message =
        std::format("{}: {}x{} is larger than {}x{}", path, image.width,
                    image.height, MAX_IMAGE_SIZE, MAX_IMAGE_SIZE);
    png_image_free(&image);
    throw std::runtime_error(message);
  }

  image.format = PNG_FORMAT_RGBA;
  Picture picture{
      .width = static_cast<int>(image.width),
      .height = static_cast<int>(image.height),
      .pixels =
          std::vector<Rgba>(static_cast<size_t>(image.width) * image.height),
  };
  if (png_image_finish_read(&image, nullptr, picture.pixels.data(), 0,
                            nullptr) == 0) {
    throw std::runtime_error(
        std::format("{}: {}", path, static_cast<const char *>(image.message)));
  }
  return picture;
}

void writePng(const std::string &path, const Picture &picture) {
  png_image image = {};
  image.version = PNG_IMAGE_VERSION;
  image.width = static_cast<png_uint_32>(picture.width);
  image.height = static_cast<png_uint_32>(picture.height);
  image.format = PNG_FORMAT_RGBA;
  if (png_image_write_to_file(&image, path.c_str(), 0, picture.pixels.data(), 0,
                              nullptr) == 0) {
    throw std::runtime_error(
        std::format("{}: {}", path, static_cast<const char *>(image.message)));
  }
}

} // namespace tilegen
