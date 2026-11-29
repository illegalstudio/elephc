#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int compare_ascending(const void *left, const void *right) {
    int a = *(const int *)left;
    int b = *(const int *)right;
    return (a > b) - (a < b);
}

static int compare_descending(const void *left, const void *right) {
    int a = *(const int *)left;
    int b = *(const int *)right;
    return (a < b) - (a > b);
}

int main(int argc, char **argv) {
    (void)argv;
    static const int seed[256] = {-39, -2, 35, -29, 8, 45, -19, 18, -46, -9, 28, -36, 1, 38, -26, 11, 48, -16, 21, -43, -6, 31, -33, 4, 41, -23, 14, -50, -13, 24, -40, -3, 34, -30, 7, 44, -20, 17, -47, -10, 27, -37, 0, 37, -27, 10, 47, -17, 20, -44, -7, 30, -34, 3, 40, -24, 13, 50, -14, 23, -41, -4, 33, -31, 6, 43, -21, 16, -48, -11, 26, -38, -1, 36, -28, 9, 46, -18, 19, -45, -8, 29, -35, 2, 39, -25, 12, 49, -15, 22, -42, -5, 32, -32, 5, 42, -22, 15, -49, -12, 25, -39, -2, 35, -29, 8, 45, -19, 18, -46, -9, 28, -36, 1, 38, -26, 11, 48, -16, 21, -43, -6, 31, -33, 4, 41, -23, 14, -50, -13, 24, -40, -3, 34, -30, 7, 44, -20, 17, -47, -10, 27, -37, 0, 37, -27, 10, 47, -17, 20, -44, -7, 30, -34, 3, 40, -24, 13, 50, -14, 23, -41, -4, 33, -31, 6, 43, -21, 16, -48, -11, 26, -38, -1, 36, -28, 9, 46, -18, 19, -45, -8, 29, -35, 2, 39, -25, 12, 49, -15, 22, -42, -5, 32, -32, 5, 42, -22, 15, -49, -12, 25, -39, -2, 35, -29, 8, 45, -19, 18, -46, -9, 28, -36, 1, 38, -26, 11, 48, -16, 21, -43, -6, 31, -33, 4, 41, -23, 14, -50, -13, 24, -40, -3, 34, -30, 7, 44, -20, 17, -47, -10, 27, -37, 0, 37, -27, 10, 47, -17, 20, -44, -7, 30, -34, 3};
    static int values[256];
    static int copy[256];
    memcpy(values, seed, sizeof(values));
    long total = 0;
    for (int i = 0; i < 399 + argc; i++) {
        memcpy(copy, values, sizeof(values));
        qsort(copy, 256, sizeof(int), compare_ascending);
        total += copy[0] + 2 * copy[128] + 3 * copy[255];
        memcpy(copy, values, sizeof(values));
        qsort(copy, 256, sizeof(int), compare_descending);
        total += 7 * copy[0] + 11 * copy[128] + 13 * copy[255];
    }
    printf("%ld\n", total);
    return 0;
}
