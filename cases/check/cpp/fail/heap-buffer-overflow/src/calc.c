#include "calc.h"

#include <stdlib.h>

int add(int left, int right) {
  int *pair = malloc(2 * sizeof(int));
  pair[0] = left;
  pair[1] = right;
  int sum = pair[0] + pair[2];
  free(pair);
  return sum;
}
