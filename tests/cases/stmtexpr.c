#define MAX(a,b) ({ int _a = (a), _b = (b); _a > _b ? _a : _b; })
int main() {
  int x = ({ int a = 3; int b = 4; a * b; });
  if (x != 12) return 1;
  if (MAX(3, 9) != 9) return 2;
  if (MAX(10, 2) != 10) return 3;
  int i = 0, s = 0;
  int r = ({ for (i = 0; i < 5; i++) s += i; s; });
  if (r != 10) return 4;
  ({ int t = 1; t; });
  return 0;
}
