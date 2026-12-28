#include "scale.h"

int scale(int value) {
#ifdef LIMITED
  if (value > 100) {
    return 100;
  }
#endif
  return value * 2;
}

int half(int value) { return value / 2; }
