#include <stdio.h>

int main(void) {
    printf("hello, world\n");

    // a bit of everything: variables, loop, function, struct
    int sum = 0;
    for (int i = 1; i <= 10; i++) {
        sum += i;
    }
    printf("1+2+...+10 = %d\n", sum);

    struct Point { int x, y; };
    struct Point p = { 3, 4 };
    printf("point = (%d, %d), distance^2 = %d\n", p.x, p.y, p.x * p.x + p.y * p.y);

    printf("bye!\n");
    return 0;
}
