#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

/* Her çağrı ~4 KiB yığın kullanır (volatile dizi derleyicinin kuyruk çağrısı/optimizasyonunu engeller). */
static unsigned long recurse(unsigned long depth, unsigned long limit) {
    volatile char buffer[4000];
    buffer[0] = (char)depth;
    buffer[3999] = (char)(depth >> 3);
    if (depth + 1 < limit)
        return recurse(depth + 1, limit) + buffer[0];
    return (unsigned long)buffer[0] + buffer[3999];
}

int main(int argc, char **argv) {
    const char *mode = argc > 1 ? argv[1] : "depth";
    if (!strcmp(mode, "depth")) {
        unsigned long mib = argc > 2 ? strtoul(argv[2], 0, 10) : 1;
        unsigned long result = recurse(0, mib * 256);
        printf("stack: %lu MiB derinlik tamam, toplam=%lu\n", mib, result);
        return 0;
    }
    if (!strcmp(mode, "buffer")) {
        /* 512 KiB'lık yerel dizi: en alt adresi henüz eşli değil; çekirdek `read` sırasında yığını büyütmeli. */
        char big[512 * 1024];
        int fds[2];
        pipe(fds);
        write(fds[1], "abc", 3);
        ssize_t n = read(fds[0], big, 3);
        printf("stack: kernel yigini buyuttu, read=%zd icerik=%.3s\n", n, big);
        return 0;
    }
    printf("kullanim: stackdemo depth N | buffer\n");
    return 2;
}
