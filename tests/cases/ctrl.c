int main() {
  int s = 0;
  for (int i = 0; i < 10; i++) { if (i == 3) continue; if (i == 8) break; s += i; }
  if (s != 22) return 1;
  int j = 0;
  while (j < 100) { j += 7; }
  if (j != 105) return 2;
  int k = 0;
  do { k++; } while (k < 5);
  if (k != 5) return 3;
  int n = 3;
  switch (n) { case 1: return 4; case 2: return 5; case 3: break; default: return 6; }
  switch (n) { case 1: case 2: return 7; default: break; }
  int c = n > 2 ? 10 : 20;
  if (c != 10) return 8;
  return 0;
}
