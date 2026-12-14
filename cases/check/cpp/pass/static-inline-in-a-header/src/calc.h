#ifndef CALC_H
#define CALC_H

int add(int left, int right);

static inline int twice(int value) { return add(value, value); }

#endif
