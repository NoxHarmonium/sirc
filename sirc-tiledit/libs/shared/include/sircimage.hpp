#ifndef SIRC_TILEDIT_SIRCIMAGE_HPP
#define SIRC_TILEDIT_SIRCIMAGE_HPP

#include <cstdint>

// The video chip uses a packed 15 bit colour: red in bits 14-10, green in 9-5
// and blue in 4-0
using SircColor = uint16_t;

// The value written to entry 0 of each palette, which is never drawn
constexpr SircColor TRANSPARENCY_COLOR = 0x0000;

#endif // SIRC_TILEDIT_SIRCIMAGE_HPP
