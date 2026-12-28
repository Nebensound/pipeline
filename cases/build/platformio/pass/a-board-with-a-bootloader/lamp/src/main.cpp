#include <Arduino.h>

void setup() {
  Serial.begin(115200);
  Serial.println("lamp " FIRMWARE_VERSION);
}

void loop() {}
