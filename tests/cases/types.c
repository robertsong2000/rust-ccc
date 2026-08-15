typedef unsigned long ulong_t;
enum Color { RED, GREEN = 5, BLUE };
union U { int i; char c[4]; };
int main() {
  char c = 300;        // truncation: 300 & 0xff = 44
  if (c != 44) return 1;
  short s = c;         // 44
  if (s != 44) return 2;
  long l = s;
  if (l != 44) return 3;
  unsigned char uc = -1;
  if (uc != 255) return 4;
  if (sizeof(char) != 1) return 5;
  if (sizeof(short) != 2) return 6;
  if (sizeof(int) != 4) return 7;
  if (sizeof(long) != 8) return 8;
  int arr[13];
  if (sizeof(arr) != 52) return 9;
  if (sizeof(union U) != 4) return 10;
  ulong_t u = 100;
  if (u != 100) return 11;
  if (RED != 0 || GREEN != 5 || BLUE != 6) return 12;
  enum Color col = BLUE;
  switch (col) { case BLUE: break; default: return 13; }
  signed char sc = -100;
  if (sc != -100) return 14;
  int neg = -1;
  unsigned int un = (unsigned int)neg;
  if (un != 4294967295u) return 15;
  if ((neg < 0) != 1) return 16;
  return 0;
}
