int main() {
  unsigned char a = 200;
  signed char b = -56;
  if ((int)(a + b) != 144) return 1;
  unsigned u = 3000000000u;
  int s = (int)u;
  if (s > 0) return 2;
  long l = u;
  if (l != 3000000000L) return 3;
  short sh = 40000;
  if (sh != -25536) return 4;
  if ((unsigned)-1 < 5) return 5;   // unsigned comparison
  long big = 1L << 62;
  if (big / (1L << 40) != 4194304) return 6;
  double d = 7.0 / 2.0;
  if (d != 3.5) return 7;
  int t = 0.5 ? 1 : 0;
  if (t != 1) return 8;
  if ((char)321 != 'A') return 9;
  return 0;
}
