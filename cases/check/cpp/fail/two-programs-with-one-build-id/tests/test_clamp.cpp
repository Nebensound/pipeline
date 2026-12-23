#include "limit.h"

int check(int found, int wanted) { return found == wanted ? 0 : 1; }

int main() {
  int failed = check(clamp(9), 5) + check(clamp(2), 2);
  failed += check(Limit(0).most, 1) + check(Limit(3).most, 3);
  return failed + check(1, 2) - 1;
}
