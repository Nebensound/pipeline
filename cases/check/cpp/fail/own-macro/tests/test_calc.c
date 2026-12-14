#include "calc.h"

#define EXPECT(condition) ((condition) ? 0 : 1)

int main(void) { return EXPECT(add(2, 3) == 5); }
