#include "nanobench/nanobench.h"

#include <tilegen.hpp>

#include <exception>
#include <iostream>

// A full screen with hundreds of colours and no two tiles alike
tilegen::Input screen() {
  tilegen::Picture picture{.width = 256, .height = 224, .pixels = {}};
  for (int y = 0; y < picture.height; ++y) {
    for (int x = 0; x < picture.width; ++x) {
      picture.pixels.push_back({.r = static_cast<uint8_t>(x),
                                .g = static_cast<uint8_t>(y),
                                .b = static_cast<uint8_t>(x * y),
                                .a = 0xFF});
    }
  }
  return {.spec = {.path = "screen.png"}, .picture = std::move(picture)};
}

int main() {
  try {
    const auto input = screen();
    ankerl::nanobench::Bench().run("Reduces and tiles a full screen", [&] {
      ankerl::nanobench::doNotOptimizeAway(tilegen::generateTiles(
          {input}, {.name = "screen", .reduceColours = true}));
    });
  } catch (const std::exception &error) {
    std::cerr << error.what() << '\n';
    return 1;
  }
  return 0;
}
