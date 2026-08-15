#define MAX(a, b) ((a) > (b) ? (a) : (b))
#define SQUARE(x) ((x) * (x))
#define N 10
#define CONCAT_(a, b) a##b
#define STR(x) #x
#define DEBUG 1
int main() {
#if DEBUG
  int on = 1;
#else
  int on = 0;
#endif
  if (!on) return 1;
  if (MAX(3, 9) != 9) return 2;
  if (SQUARE(7) != 49) return 3;
  if (N != 10) return 4;
  int CONCAT_(va, r) = 33;
  if (var != 33) return 5;
  char *s = STR(hello);
  if (s[0] != 'h') return 6;
#ifdef N
  if (N != 10) return 7;
#endif
#ifndef UNDEF_THING
  int ok = 1;
#else
  int ok = 0;
#endif
  if (!ok) return 8;
  return 0;
}
