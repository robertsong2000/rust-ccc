#define line 1000
#line line
int main() {
#if 1000 != __LINE__
  return 1;
#endif
  return 0;
}
