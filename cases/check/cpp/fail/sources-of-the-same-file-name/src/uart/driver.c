#include "drivers.h"

static int limit(int value) {
  if (value > 5) {
    return 5;
  }
  return value;
}

int uart_send(int value) { return limit(value); }
