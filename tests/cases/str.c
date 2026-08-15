int main() {
  char buf[16];
  char *s = "hello";
  int n = 0;
  while (s[n]) n++;
  if (n != 5) return 1;
  buf[0] = 'h'; buf[1] = 'i'; buf[2] = 0;
  if (buf[1] != 'i') return 2;
  char msg[] = "world";
  if (msg[0] != 'w' || msg[4] != 'd' || msg[5] != 0) return 3;
  return 0;
}
