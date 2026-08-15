int main() {
  double d = 3.5;
  if (d + 1.5 != 5.0) return 1;
  if (d * 2.0 != 7.0) return 2;
  double e = d / 2.0;
  if (e != 1.75) return 3;
  float f = 2.5f;
  if (f + f != 5.0) return 4;  // hmm: float+float = float
  int i = (int)9.99;
  if (i != 9) return 5;
  double g = (double)7;
  if (g != 7.0) return 6;
  if (d > 3.0 != 1) return 7;
  return 0;
}
