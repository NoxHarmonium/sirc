#ifndef SIRC_TILEDIT_PNGIO_HPP
#define SIRC_TILEDIT_PNGIO_HPP

#include "tilegen.hpp"

#include <string>

namespace tilegen {

// Both throw std::runtime_error if the file cannot be read or written
Picture readPng(const std::string &path);
void writePng(const std::string &path, const Picture &picture);

} // namespace tilegen

#endif // SIRC_TILEDIT_PNGIO_HPP
