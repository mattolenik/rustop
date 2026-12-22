// The driver's own sensitivity, for the `matches_the_driver` test:
//   cc -DFIXEDPT_BITS=64 -I/usr/src/maccel-0.5.9 dev/sens.c -lm -o sens
//   sens MODE P1 [P2 P3 P4]   mode 0-3, then its parameters in the panel's order
// Prints the X sensitivity at 0.5, 1.0 … 64.0 counts/ms as the raw fixed-point integer, one per
// line, flushed each time: a quotient too big for the driver's idivq kills it mid-way.
#include "accel.h"
#include <stdio.h>
#include <stdlib.h>

int main(int argc, char **argv) {
  if (argc < 2)
    return 2;
  fpt p[4] = {0};
  for (int i = 0; i < 4 && i + 2 < argc; i++)
    p[i] = fpt_rconst(atof(argv[i + 2]));
  struct accel_args a = {.sens_mult = FIXEDPT_ONE,
                         .yx_ratio = FIXEDPT_ONE,
                         .input_dpi = fpt_fromint(1000),
                         .tag = atoi(argv[1])};
  switch (a.tag) {
  case linear:
    a.args.linear = (struct linear_curve_args){p[0], p[1], p[2]};
    break;
  case natural:
    a.args.natural = (struct natural_curve_args){p[0], p[1], p[2]};
    break;
  case synchronous:
    a.args.synchronous = (struct synchronous_curve_args){p[0], p[1], p[2], p[3]};
    break;
  default:
    break;
  }
  for (int i = 1; i <= 128; i++) {
    printf("%ld\n", (long)sensitivity(fpt_rconst(i * 0.5), a).x);
    fflush(stdout);
  }
  return 0;
}
