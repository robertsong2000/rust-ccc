int printf(const char *, ...);
int strlen(const char *);
void *malloc(unsigned long);
void free(void *);
int strcmp(const char *, const char *);
int main() {
  if (strlen("hello world") != 11) return 1;
  char *p = malloc(100);
  if (!p) return 2;
  for (int i = 0; i < 20; i++) p[i] = 'a' + i;
  p[20] = 0;
  if (strcmp(p, "abcdefghijklmnopqrst") != 0) return 3;
  free(p);
  return 0;
}
