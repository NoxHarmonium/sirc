#include "pngio.hpp"

#include <png.h>

#include <format>
#include <stdexcept>
#include <vector>

namespace tilegen {

static_assert(sizeof(Rgba) == 4, "libpng reads straight into the pixels");

namespace {

// Reading to 8 bits would round a nearly opaque or nearly clear pixel of a 16
// bit image to one that is allowed, so look at the alpha before that
void checkDeepAlpha(const std::string &path) {
  png_image image = {};
  image.version = PNG_IMAGE_VERSION;
  const auto fail = [&path, &image] {
    return std::runtime_error(
        std::format("{}: {}", path, static_cast<const char *>(image.message)));
  };
  if (png_image_begin_read_from_file(&image, path.c_str()) == 0) {
    throw fail();
  }

  image.format = PNG_FORMAT_LINEAR_RGB_ALPHA;
  std::vector<png_uint_16> samples(PNG_IMAGE_SIZE(image) / sizeof(png_uint_16));
  if (png_image_finish_read(&image, nullptr, samples.data(), 0, nullptr) == 0) {
    throw fail();
  }
  for (size_t i = 0; i * 4 < samples.size(); ++i) {
    const auto alpha = samples[i * 4 + 3];
    if (alpha != 0 && alpha != 0xFFFF) {
      throw std::runtime_error(std::format(
          "{}: the pixel at {},{} is partly transparent (16 bit alpha {})",
          path, i % image.width, i / image.width, alpha));
    }
  }
}

} // namespace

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

  // The source's format, until it is replaced below
  if ((image.format & PNG_FORMAT_FLAG_LINEAR) != 0) {
    checkDeepAlpha(path);
    // A 16 bit file that names no gamma holds sRGB colours, like any other
    image.flags |= PNG_IMAGE_FLAG_16BIT_sRGB;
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
