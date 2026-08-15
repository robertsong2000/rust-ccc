int main() {
  int i = 0, s = 0;
loop:
  s += i;
  i++;
  if (i < 10) goto loop;
  if (s != 45) return 1;
  int n = 0;
  for (n = 0; n < 5; n++) {
    if (n == 3) goto out;
  }
out:
  if (n != 3) return 2;
  return 0;
}
