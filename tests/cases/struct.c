struct Point { int x, y; };
struct Rect { struct Point tl, br; };
int area(struct Rect *r) {
  int w = r->br.x - r->tl.x;
  int h = r->tl.y - r->br.y;
  return w * h;
}
int main() {
  struct Point p = {3, 4};
  if (p.x != 3 || p.y != 4) return 1;
  struct Rect r = {{1, 5}, {4, 1}};
  if (area(&r) != 12) return 2;
  r.tl.x = 2;
  if (area(&r) != 9) return 3;
  struct Point q = p;
  q.x = 100;
  if (p.x != 3) return 4;
  if (q.x != 100) return 5;
  return 0;
}
