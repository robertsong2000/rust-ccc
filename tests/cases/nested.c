struct Inner { int a[3]; char tag; };
struct Outer { struct Inner in; struct Inner *ptr; short count; };
int main() {
  struct Inner i1 = {{1, 2, 3}, 'x'};
  struct Outer o;
  o.in = i1;
  if (o.in.a[2] != 3) return 1;
  if (o.in.tag != 'x') return 2;
  o.ptr = &i1;
  if (o.ptr->a[0] != 1) return 3;
  if (o.ptr->tag != 'x') return 4;
  i1.a[1] = 99;
  if (o.ptr->a[1] != 99) return 5;
  if (sizeof(struct Outer) != sizeof(struct Inner) * 2 + 8) return 6;
  return 0;
}
