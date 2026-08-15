int main() {
  int m[3][4];
  int c = 0;
  for (int i = 0; i < 3; i++)
    for (int j = 0; j < 4; j++)
      m[i][j] = c++;
  if (m[0][0] != 0) return 1;
  if (m[2][3] != 11) return 2;
  if (m[1][2] != 6) return 3;
  int g[2][3] = {{1,2,3},{4,5,6}};
  if (g[1][0] != 4) return 4;
  if (g[0][2] + g[1][2] != 9) return 5;
  return 0;
}
