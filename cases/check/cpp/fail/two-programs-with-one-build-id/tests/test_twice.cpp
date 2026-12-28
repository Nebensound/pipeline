#include "limit.h"

int check(int value) { return twice(value) - 2 * value; }

int main() { return check(4); }
