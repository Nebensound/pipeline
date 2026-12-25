#pragma once

inline int steps(int value) {
  int sum = 0;
  for (int i = 0; i < value; ++i) {
    sum += i;
  }
  for (int i = 0; i < value; ++i) {
    sum += i;
  }
  for (int i = 0; i < value; ++i) {
    sum += i;
  }
  for (int i = 0; i < value; ++i) {
    sum += i;
  }
  for (int i = 0; i < value; ++i) {
    sum += i;
  }
  for (int i = 0; i < value; ++i) {
    sum += i;
  }
  return sum;
}
