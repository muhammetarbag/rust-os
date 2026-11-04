#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int main(int argc, char **argv) {
    printf("merhaba musl! argc=%d\n", argc);
    for (int i = 0; i < argc; i++)
        printf("argv[%d]=%s\n", i, argv[i]);

    char *buffer = malloc(300000);
    if (!buffer) {
        puts("malloc basarisiz");
        return 1;
    }
    memset(buffer, 'x', 299999);
    buffer[299999] = 0;
    printf("malloc ok: %zu bayt\n", strlen(buffer));
    free(buffer);

    double value = 1.5;
    printf("kayan nokta: %.2f\n", value * 3.0);
    return 0;
}
