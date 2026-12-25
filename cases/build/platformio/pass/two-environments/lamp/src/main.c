#include <avr/io.h>

static const char version[] = "lamp " FIRMWARE_VERSION;

int main(void) {
  DDRB = 0xff;
  for (const char *at = version; *at != '\0'; ++at) {
    PORTB = (unsigned char)*at;
  }
  return 0;
}
