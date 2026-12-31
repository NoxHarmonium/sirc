#include "pngio.hpp"
#include "tilegen.hpp"

#include <filesystem>
#include <format>
#include <fstream>
#include <stdexcept>
#include <system_error>

namespace tilegen {
namespace {

// Files written beside their destinations, to be moved over them together.
// Whatever has not been moved is deleted
class Staged {
public:
  Staged() = default;
  Staged(const Staged &) = delete;
  Staged &operator=(const Staged &) = delete;
  Staged(Staged &&) = delete;
  Staged &operator=(Staged &&) = delete;

  ~Staged() {
    for (const auto &[temporary, destination] : _files) {
      std::error_code ignored;
      std::filesystem::remove(temporary, ignored);
    }
  }

  std::string add(const std::filesystem::path &destination) {
    if (std::filesystem::is_directory(destination)) {
      throw std::runtime_error(
          std::format("{}: is a directory", destination.string()));
    }
    auto temporary = destination;
    temporary += ".tmp";
    _files.emplace_back(temporary, destination);
    return temporary.string();
  }

  // In the order they were added
  void publish() {
    for (const auto &[temporary, destination] : _files) {
      std::filesystem::rename(temporary, destination);
    }
    _files.clear();
  }

private:
  std::vector<std::pair<std::filesystem::path, std::filesystem::path>> _files;
};

void writeText(const std::string &path, const std::string &text) {
  std::ofstream file(path, std::ios::binary);
  file << text;
  file.close();
  if (!file) {
    throw std::runtime_error(std::format("{}: could not write the file", path));
  }
}

} // namespace

void writeOutputs(const Result &result, const std::vector<Input> &inputs,
                  const std::string &asmPath,
                  const std::string &previewDirectory) {
  const std::filesystem::path output(asmPath);
  if (output.extension() != ".sasm") {
    throw std::invalid_argument("the output file must end in .sasm");
  }

  std::vector<std::filesystem::path> previews;
  if (!previewDirectory.empty()) {
    const std::filesystem::path directory(previewDirectory);
    std::filesystem::create_directories(directory);
    for (const auto &map : result.tilemaps) {
      const auto preview = directory / (map.name + ".png");
      // A preview in the images' own folder would replace the original
      for (const auto &input : inputs) {
        if (std::filesystem::exists(preview) &&
            std::filesystem::exists(input.spec.path) &&
            std::filesystem::equivalent(preview, input.spec.path)) {
          throw std::invalid_argument(std::format(
              "{}: the preview would overwrite an image", preview.string()));
        }
      }
      previews.push_back(preview);
    }
  }

  Staged staged;
  for (size_t i = 0; i < previews.size(); ++i) {
    writePng(staged.add(previews[i]), renderPreview(result, i));
  }
  writeText(
      staged.add(std::filesystem::path(output).replace_extension(".sinc")),
      toInclude(result));
  writeText(staged.add(output), toAsm(result));
  staged.publish();
}

} // namespace tilegen
