#define EMPTY
#define CAT(a,b) a##b
#define XCAT(a,b) CAT(a,b)
#define F(x) ((x)+1)
#define G(x) F(F(x))
#define LOOP F(F(F(1)))
int main() {
  EMPTY int CAT(my, var) = 5;
  if (myvar != 5) return 1;
  int XCAT(ab, cd) = 6;
  if (abcd != 6) return 2;
  if (G(2) != ((2+1+1)+1)) return 3;
  if (G(2) != 5) return 4;
  if (LOOP != 4) return 5;
#if 1 + 2 * 3 == 7
  int ok = 1;
#else
  int ok = 0;
#endif
  if (!ok) return 6;
#if defined(UNDEF) || (2 > 1)
  int ok2 = 1;
#else
  int ok2 = 0;
#endif
  if (!ok2) return 7;
  return 0;
}
