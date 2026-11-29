#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int compare_ints(const void *left, const void *right) {
    int a = *(const int *)left;
    int b = *(const int *)right;
    return (a > b) - (a < b);
}

int main(int argc, char **argv) {
    (void)argv;
    int nums[64];
    int values[64];
    for (int i = 0; i < 64; i++) {
        nums[i] = i + 1;
    }
    long total = 0;
    for (int i = 0; i < 1999 + argc; i++) {
        memcpy(values, nums, sizeof(nums));
        qsort(values, 64, sizeof(int), compare_ints);
        total += values[0] + values[63];
    }
    printf("%ld\n", total);
    return 0;
}
