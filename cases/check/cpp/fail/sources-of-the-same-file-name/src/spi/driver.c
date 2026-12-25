#include "drivers.h"

static int limit(int value) { return value; }

int spi_send(int value) { return limit(value); }
