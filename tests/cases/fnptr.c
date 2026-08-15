int add(int a, int b) { return a + b; }
int sub(int a, int b) { return a - b; }
int apply(int (*f)(int, int), int x, int y) { return f(x, y); }
int main() {
  int (*fp)(int, int) = add;
  if (fp(3, 4) != 7) return 1;
  if (apply(add, 10, 4) != 14) return 2;
  if (apply(sub, 10, 4) != 6) return 3;
  return 0;
}
