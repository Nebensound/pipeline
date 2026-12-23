#include "drivers.h"

int main(void) { return spi_send(1) - uart_send(1); }
