struct P { int x, y; } __attribute__((packed));
int f(int (*)[5]);
int g(int x[static 5]) { return x[0] + x[4]; }
int main() {
  struct P p = {1, 2};
  if (p.x != 1 || p.y != 2) return 1;
  if (sizeof(struct P) != 8) return 2;
  int arr[5] = {10, 20, 30, 40, 50};
  if (g(arr) != 60) return 3;
  int a = __builtin_expect(5, 0);
  if (a != 5) return 4;
  return 0;
}
