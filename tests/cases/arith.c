int main() {
  int a = 17, b = 5;
  if (a + b != 22) return 1;
  if (a - b != 12) return 2;
  if (a * b != 85) return 3;
  if (a / b != 3) return 4;
  if (a % b != 2) return 5;
  if (-a != -17) return 6;
  if (~a != -18) return 7;
  if (!a != 0) return 8;
  long x = 1L << 40;
  if (x != 1099511627776L) return 9;
  unsigned u = 0xFFFFFFFFu;
  if (u / 3 != 1431655765u) return 10;
  return 0;
}
