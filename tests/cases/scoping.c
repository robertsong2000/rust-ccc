int x = 100;
int main() {
  if (x != 100) return 1;
  int x = 5;
  if (x != 5) return 2;
  {
    int x = 10;
    if (x != 10) return 3;
    x++;
    if (x != 11) return 4;
  }
  if (x != 5) return 5;
  for (int x = 0; x < 3; x++) {
    if (x > 2) return 6;
  }
  if (x != 5) return 7;
  return 0;
}
