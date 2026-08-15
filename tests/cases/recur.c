int fib(int n) { return n < 2 ? n : fib(n-1) + fib(n-2); }
int gcd(int a, int b) { return b == 0 ? a : gcd(b, a % b); }
int main() {
  if (fib(15) != 610) return 1;
  if (gcd(1071, 462) != 21) return 2;
  return 0;
}
