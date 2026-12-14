#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <signal.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

static _Alignas(4096) volatile unsigned char nonvma_page[4096];

static size_t page_size(void) {
    return 4096;
}

static int child_status(pid_t child) {
    int status = 0;
    if (waitpid(child, &status, 0) != child)
        return -1;
    if (WIFEXITED(status))
        return WEXITSTATUS(status) == 142 || WEXITSTATUS(status) == 0 ? WEXITSTATUS(status) : -1;
    return WIFSIGNALED(status) && WTERMSIG(status) == SIGSEGV ? 142 : -1;
}

static int cow_prot_read(void) {
    volatile unsigned char *page = mmap(NULL, page_size(), PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (page == MAP_FAILED)
        return 1;
    page[0] = 42;
    pid_t child = fork();
    if (child == 0) {
        if (mprotect((void *)page, page_size(), PROT_READ) != 0)
            _exit(2);
        page[0] = 99;
        _exit(0);
    }
    if (child < 0)
        return 1;
    int status = child_status(child);
    unsigned parent = page[0];
    int ok = status == 142 && parent == 42;
    munmap((void *)page, page_size());
    printf("cow-prot-read: SIGSEGV %s ebeveyn=%u\n", ok ? "alindi" : "HATA", parent);
    return ok ? 0 : 1;
}

static int cow_prot_rw(void) {
    volatile unsigned char *page = mmap(NULL, page_size(), PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (page == MAP_FAILED)
        return 1;
    page[0] = 42;
    pid_t child = fork();
    if (child == 0) {
        if (mprotect((void *)page, page_size(), PROT_READ) != 0 ||
            mprotect((void *)page, page_size(), PROT_READ | PROT_WRITE) != 0)
            _exit(2);
        page[0] = 99;
        _exit(page[0] == 99 ? 0 : 3);
    }
    if (child < 0)
        return 1;
    int status = child_status(child);
    int ok = status == 0 && page[0] == 42;
    printf("cow-prot-rw: cocuk=%s ebeveyn=%u\n", status == 0 ? "99" : "HATA", page[0]);
    munmap((void *)page, page_size());
    return ok ? 0 : 1;
}

static int mprotect_nonvma(void) {
    nonvma_page[0] = 42;
    pid_t child = fork();
    if (child == 0) {
        if (mprotect((void *)nonvma_page, page_size(), PROT_READ) != 0)
            _exit(2);
        nonvma_page[0] = 99;
        _exit(0);
    }
    if (child < 0)
        return 1;
    int status = child_status(child);
    int ok = status == 142 && nonvma_page[0] == 42;
    printf("mprotect-nonvma: SIGSEGV %s ebeveyn=%u\n", ok ? "alindi" : "HATA", nonvma_page[0]);
    return ok ? 0 : 1;
}

static int prot_none(void) {
    volatile unsigned char *page = mmap(NULL, page_size(), PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (page == MAP_FAILED)
        return 1;
    page[0] = 7;
    int ok = 1;
    for (int write_access = 0; write_access <= 1; ++write_access) {
        if (mprotect((void *)page, page_size(), PROT_NONE) != 0)
            return 1;
        pid_t child = fork();
        if (child == 0) {
            if (write_access)
                page[0] = 8;
            else
                (void)page[0];
            _exit(0);
        }
        if (child < 0)
            return 1;
        ok &= child_status(child) == 142;
    }
    if (mprotect((void *)page, page_size(), PROT_READ | PROT_WRITE) != 0)
        ok = 0;
    printf("prot-none: okuma+yazma SIGSEGV %s\n", ok ? "ok" : "HATA");
    munmap((void *)page, page_size());
    return ok ? 0 : 1;
}

static int munmap_reuse(void) {
    size_t page = page_size();
    unsigned char *range = mmap(NULL, page * 3, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (range == MAP_FAILED)
        return 1;
    void *hole = range + page;
    int ok = munmap(hole, page) == 0;
    void *replacement = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    ok &= replacement == hole;
    munmap(range, page);
    munmap(replacement, page);
    munmap(range + page * 2, page);
    printf("munmap-reuse: ayni_adres=%d\n", replacement == hole);
    return ok ? 0 : 1;
}

static int file_ram_or_ext(const char *path, const char *label) {
    static const char contents[] = "file-mmap";
    int fd = open(path, O_CREAT | O_TRUNC | O_RDWR, 0600);
    if (fd < 0 || write(fd, contents, sizeof contents - 1) != (ssize_t)(sizeof contents - 1)) {
        if (fd >= 0)
            close(fd);
        return 1;
    }
    close(fd);
    fd = open(path, O_RDONLY);
    if (fd < 0)
        return 1;
    unsigned char *page = mmap(NULL, page_size(), PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0);
    unsigned char *syscall_source = mmap(NULL, page_size(), PROT_READ, MAP_PRIVATE, fd, 0);
    unsigned char *syscall_dest = mmap(NULL, page_size(), PROT_WRITE, MAP_PRIVATE, fd, 0);
    close(fd);
    if (page == MAP_FAILED || syscall_source == MAP_FAILED || syscall_dest == MAP_FAILED)
        return 1;
    int ok = memcmp(page, contents, sizeof contents - 1) == 0 && page[sizeof contents - 1] == 0;
    page[0] = 'X';
    fd = open(path, O_RDONLY);
    char file_byte = 0;
    ok &= fd >= 0 && read(fd, &file_byte, 1) == 1 && file_byte == 'f';
    if (fd >= 0)
        close(fd);

    int pipefd[2];
    int syscall_copy = pipe(pipefd) == 0;
    if (syscall_copy) {
        syscall_copy &= write(pipefd[1], syscall_source, sizeof contents - 1) == (ssize_t)(sizeof contents - 1);
        syscall_copy &= read(pipefd[0], syscall_dest, sizeof contents - 1) == (ssize_t)(sizeof contents - 1);
        syscall_copy &= memcmp(syscall_dest, contents, sizeof contents - 1) == 0;
        ok &= syscall_copy;
        close(pipefd[0]);
        close(pipefd[1]);
    }

    pid_t child = fork();
    if (child == 0) {
        page[1] = 'Y';
        _exit(page[1] == 'Y' ? 0 : 3);
    }
    if (child < 0)
        ok = 0;
    else
        ok &= child_status(child) == 0 && page[1] == 'i';

    printf("file-%s: izolasyon=%d fork_izolasyon=%d syscall_oku=%d sifir_dolgu=%d\n",
           label, ok, ok, syscall_copy, page[sizeof contents - 1] == 0);
    munmap(page, page_size());
    munmap(syscall_source, page_size());
    munmap(syscall_dest, page_size());
    return ok ? 0 : 1;
}

static int file_tarfs(void) {
    int fd = open("/bin/free", O_RDONLY);
    if (fd < 0)
        return 1;
    unsigned char *page = mmap(NULL, page_size(), PROT_READ, MAP_PRIVATE, fd, 0);
    close(fd);
    if (page == MAP_FAILED)
        return 1;
    int ok = page[0] == 0x7f && page[1] == 'E' && page[2] == 'L' && page[3] == 'F';
    printf("file-tarfs: ok=%d\n", ok);
    munmap(page, page_size());
    return ok ? 0 : 1;
}

static int errors(void) {
    size_t page = page_size();
    int mmap_len = 1, mmap_fixed = 1, unmap_align = 1, protect_align = 1;
    int mmap_offset = 1, mmap_dir = 1, enomem = 1, ebadf = 1, eacces = 1;
    errno = 0;
    mmap_len &= mmap(NULL, 0, PROT_READ, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) == MAP_FAILED && errno == EINVAL;
    errno = 0;
    mmap_fixed &= mmap((void *)1, page, PROT_READ, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0) == MAP_FAILED && errno == EINVAL;
    errno = 0;
    ebadf &= mmap(NULL, page, PROT_READ, MAP_PRIVATE, 999, 0) == MAP_FAILED && errno == EBADF;
    errno = 0;
    unmap_align &= munmap((void *)1, page) == -1 && errno == EINVAL;
    errno = 0;
    errno = 0;
    long protect_result = syscall(10, 1, page, PROT_READ);
    int protect_errno = errno;
    protect_align &= protect_result == -1 && protect_errno == EINVAL;
    errno = 0;
    enomem &= mprotect((void *)0x700000000000ULL, page, PROT_READ) == -1 && errno == ENOMEM;
    errno = 0;
    enomem &= mprotect((void *)0x00007ffffffff000ULL, page * 2, PROT_READ) == -1 && errno == ENOMEM;

    int fd = open("/tmp/mmap-error", O_CREAT | O_TRUNC | O_WRONLY, 0600);
    if (fd < 0)
        return 1;
    write(fd, "x", 1);
    errno = 0;
    eacces &= mmap(NULL, page, PROT_READ, MAP_PRIVATE, fd, 0) == MAP_FAILED && errno == EACCES;
    close(fd);
    fd = open("/tmp/mmap-error", O_RDONLY);
    if (fd < 0)
        return 1;
    errno = 0;
    mmap_offset &= mmap(NULL, page, PROT_READ, MAP_PRIVATE, fd, 1) == MAP_FAILED && errno == EINVAL;
    close(fd);
    fd = open("/", O_RDONLY | O_DIRECTORY);
    if (fd < 0)
        return 1;
    errno = 0;
    mmap_dir &= mmap(NULL, page, PROT_READ, MAP_PRIVATE, fd, 0) == MAP_FAILED && errno == ENODEV;
    close(fd);
    printf("errors: len=%d fixed=%d munmap=%d mprotect=%d/%ld/%d offset=%d directory=%d enomem=%d ebadf=%d eacces=%d\n",
           mmap_len, mmap_fixed, unmap_align, protect_align, protect_result, protect_errno,
           mmap_offset, mmap_dir, enomem, ebadf, eacces);
    return mmap_len && mmap_fixed && unmap_align && protect_align && mmap_offset && mmap_dir &&
                   enomem && ebadf && eacces
               ? 0
               : 1;
}

int main(int argc, char **argv) {
    if (argc != 2)
        return 2;
    if (!strcmp(argv[1], "cow_prot_read"))
        return cow_prot_read();
    if (!strcmp(argv[1], "cow_prot_rw"))
        return cow_prot_rw();
    if (!strcmp(argv[1], "mprotect_nonvma"))
        return mprotect_nonvma();
    if (!strcmp(argv[1], "prot_none"))
        return prot_none();
    if (!strcmp(argv[1], "munmap_reuse"))
        return munmap_reuse();
    if (!strcmp(argv[1], "file_tarfs"))
        return file_tarfs();
    if (!strcmp(argv[1], "file_ramfs"))
        return file_ram_or_ext("/tmp/mmap.dat", "ramfs");
    if (!strcmp(argv[1], "file_ext2"))
        return file_ram_or_ext("/data/mmap.dat", "ext2");
    if (!strcmp(argv[1], "errors"))
        return errors();
    return 2;
}
