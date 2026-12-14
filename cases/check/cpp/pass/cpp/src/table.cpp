#include "table.hpp"

#include <array>

namespace table {

namespace {

// nebensound:allow(format) rows of four, as the data sheet prints them
// clang-format off
constexpr std::array<int, 8> kWeights = {
    1,  2,  4,  8,
    16, 32, 64, 128,
};
// clang-format on

}  // namespace

int weight(int index) { return kWeights.at(static_cast<std::size_t>(index)); }

}  // namespace table
