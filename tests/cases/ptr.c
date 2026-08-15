int main() {
  int arr[5] = {10, 20, 30, 40, 50};
  int *p = arr;
  if (*p != 10) return 1;
  if (*(p + 2) != 30) return 2;
  p += 3;
  if (*p != 40) return 3;
  if (p - arr != 3) return 4;
  if (arr[4] != 50) return 5;
  int **pp = &p;
  if (**pp != 40) return 6;
  *p = 99;
  if (arr[3] != 99) return 7;
  return 0;
}
