#include "calc.h"

int check(int found) { return found != 5; }

int main(void) { return check(add(2, 3)); }
