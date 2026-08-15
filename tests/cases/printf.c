int printf(const char *, ...);
int main() {
  printf("int: %d\n", 42);
  printf("neg: %d\n", -12345);
  printf("str: %s!\n", "ok");
  printf("char: %c\n", 'A');
  long big = 123456789012345L;
  printf("long: %ld\n", big);
  printf("hex: %x\n", 48879);
  printf("multi: %d %d %d\n", 1, 2, 3);
  printf("float-ish: %d\n", (int)3.7);
  return 0;
}
