struct S { int a; union { int b1; int b2; }; struct { int c; }; };
int main() {
  struct S v;
  v.a = 1; v.b1 = 2; v.c = 3;
  if (v.a + v.b2 + v.c != 6) return 1;
  if (sizeof(struct S) != 12) return 2;
  return 0;
}
