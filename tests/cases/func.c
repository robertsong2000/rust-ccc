int add(int a, int b) { return a + b; }
int fib(int n) { if (n < 2) return n; return fib(n - 1) + fib(n - 2); }
void no_ret(int *p) { *p = 7; }
int many(int a, int b, int c, int d, int e, int f, int g, int h) { return a+b+c+d+e+f+g+h; }
int main() {
  if (add(3, 4) != 7) return 1;
  if (fib(10) != 55) return 2;
  int x;
  no_ret(&x);
  if (x != 7) return 3;
  if (many(1,2,3,4,5,6,7,8) != 36) return 4;
  return 0;
}
