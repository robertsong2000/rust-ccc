struct Flags { unsigned a : 3; unsigned b : 5; int c : 8; unsigned d : 16; int e; };
struct Bits2 { unsigned x : 1, y : 1, z : 30; };
struct Tree { void *chain; void *type; enum TC { C1 = 148, C2 = 149 } code : 8; unsigned side : 1; };
int main() {
  struct Flags f = {5, 20, -100, 60000, 7};
  if (f.a != 5 || f.b != 20 || f.c != -100 || f.d != 60000 || f.e != 7) return 1;
  f.a = 9; if (f.a != 1) return 2;
  f.b += 10; if (f.b != 30) return 3;
  f.c -= 50; if (f.c != -150) return 4;
  struct Bits2 q; q.x = 1; q.y = 0; q.z = 1073741823u;
  if (!q.x || q.y || q.z != 1073741823u) return 5;
  if (sizeof(struct Flags) != 12) return 6;
  struct Tree t; t.code = C1; t.side = 1;
  if (t.code != 148 || t.side != 1) return 7;
  return 0;
}
