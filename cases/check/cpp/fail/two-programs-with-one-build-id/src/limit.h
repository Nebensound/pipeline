#pragma once

int twice(int value);

inline int clamp(int value) {
  if (value > 5) {
    return 5;
  }
  return value;
}

struct Limit {
  int most;
  explicit Limit(int value) : most(value > 1 ? value : 1) {}
};
