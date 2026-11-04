#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define CHECK(condition)                                                              \
    do {                                                                              \
        if (!(condition)) {                                                           \
            printf("c-sys: BASARISIZ satir %d: %s (errno=%d)\n", __LINE__, #condition, errno); \
            return 1;                                                                 \
        }                                                                             \
    } while (0)

static int compare(const void *a, const void *b) {
    return *(const int *)a - *(const int *)b;
}

int main(void) {
    /* stdio ile dosya yazma ve okuma */
    FILE *file = fopen("/tmp/c.txt", "w");
    CHECK(file);
    CHECK(fprintf(file, "satir1\nsatir2 %d\n", 42) > 0);
    CHECK(fclose(file) == 0);

    file = fopen("/tmp/c.txt", "r");
    CHECK(file);
    char line[64];
    CHECK(fgets(line, sizeof line, file));
    CHECK(strcmp(line, "satir1\n") == 0);
    CHECK(fgets(line, sizeof line, file));
    int number = 0;
    CHECK(sscanf(line, "satir2 %d", &number) == 1 && number == 42);
    CHECK(fgets(line, sizeof line, file) == NULL && feof(file));
    fclose(file);

    /* stat */
    struct stat info;
    CHECK(stat("/tmp/c.txt", &info) == 0 && S_ISREG(info.st_mode) && info.st_size == 17);
    CHECK(stat("/tmp", &info) == 0 && S_ISDIR(info.st_mode));
    CHECK(stat("/olmayan", &info) == -1 && errno == ENOENT);

    /* dizin okuma */
    DIR *directory = opendir("/bin");
    CHECK(directory);
    int found = 0, count = 0;
    struct dirent *entry;
    while ((entry = readdir(directory))) {
        count++;
        if (strcmp(entry->d_name, "c-sys") == 0)
            found = 1;
    }
    closedir(directory);
    CHECK(found && count > 10);

    /* çalışma dizini */
    char cwd[128];
    CHECK(getcwd(cwd, sizeof cwd));
    CHECK(chdir("/tmp") == 0);
    CHECK(getcwd(cwd, sizeof cwd) && strcmp(cwd, "/tmp") == 0);

    /* standart kütüphane */
    int array[] = {5, 3, 9, 1, 7};
    qsort(array, 5, sizeof(int), compare);
    CHECK(array[0] == 1 && array[1] == 3 && array[4] == 9);
    char text[32];
    snprintf(text, sizeof text, "%05.1f|%x", 3.14159, 255);
    CHECK(strcmp(text, "003.1|ff") == 0);
    CHECK(strtol("-1234", NULL, 10) == -1234);

    /* büyük bellek: mmap ile ayrılır, realloc kopyalayarak büyür */
    size_t big = 5 * 1024 * 1024;
    char *memory = malloc(big);
    CHECK(memory);
    memset(memory, 7, big);
    memory = realloc(memory, big * 2);
    CHECK(memory && memory[big - 1] == 7);
    free(memory);

    /* pipe + fork + dup2 + exec: çocuk /bin/echo'yu çalıştırır, çıktısı borudan gelir */
    int fds[2];
    CHECK(pipe(fds) == 0);
    pid_t pid = fork();
    CHECK(pid >= 0);
    if (pid == 0) {
        dup2(fds[1], 1);
        close(fds[0]);
        close(fds[1]);
        execl("/bin/echo", "echo", "cocuktan", "selam", (char *)0);
        _exit(127);
    }
    close(fds[1]);
    /* Boru mesaj sınırı korumaz: çocuk çıktıyı parça parça yazabilir, dosya sonuna kadar okunmalı. */
    char output[64] = {0};
    size_t length = 0;
    ssize_t received;
    while (length < sizeof output - 1 && (received = read(fds[0], output + length, sizeof output - 1 - length)) > 0)
        length += received;
    close(fds[0]);
    int status;
    CHECK(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    CHECK(length > 0 && strcmp(output, "cocuktan selam\n") == 0);

    /* çıkış kodu */
    pid = fork();
    CHECK(pid >= 0);
    if (pid == 0)
        _exit(9);
    CHECK(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 9);

    CHECK(time(NULL) >= 0);

    printf("c-sys: tum adimlar basarili\n");
    return 0;
}
