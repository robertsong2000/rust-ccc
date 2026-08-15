int counter = 5;
int table[4] = {1, 2, 3, 4};
int zero_arr[10];
char *msg = "global";
struct P { int a, b; };
struct P gp = {7, 8};
int bump(void) { return counter++; }
int main() {
  if (counter != 5) return 1;
  if (bump() != 5) return 2;
  if (counter != 6) return 3;
  if (table[2] != 3) return 4;
  if (zero_arr[7] != 0) return 5;
  if (gp.b != 8) return 6;
  if (msg[0] != 'g') return 7;
  static int slocal = 100;
  slocal++;
  if (slocal != 101) return 8;
  return 0;
}
