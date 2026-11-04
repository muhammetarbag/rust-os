#include <stdio.h>
#include <string.h>

int fibonacci(int n) {
    return n < 2 ? n : fibonacci(n - 1) + fibonacci(n - 2);
}

int main(int argc, char **argv) {
    const char *name = argc > 1 ? argv[1] : "dunya";
    printf("derleyici calisti: merhaba %s (fib(20)=%d, uzunluk=%zu)\n", name, fibonacci(20), strlen(name));
    return 7;
}
