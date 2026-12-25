#include <avr/io.h>

#include "blinks.h"

int main(void) {
  DDRB = 0xff;
  for (int blink = 0; blink < BLINKS; ++blink) {
    PORTB = (unsigned char)blink;
  }
  return 0;
}
