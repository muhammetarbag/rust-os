#define _DEFAULT_SOURCE
#define _XOPEN_SOURCE 700
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/wait.h>
#include <termios.h>
#include <unistd.h>

#ifndef TIOCGPTN
#define TIOCGPTN 0x80045430
#endif
#ifndef TIOCSPTLCK
#define TIOCSPTLCK 0x40045431
#endif

static volatile sig_atomic_t received_winch;

static void on_winch(int signal_number) {
    received_winch = signal_number == SIGWINCH;
}

#define CHECK(condition)                                                        \
    do {                                                                        \
        if (!(condition)) {                                                     \
            printf("ttydemo: BASARISIZ satir %d errno=%d\n", __LINE__, errno);  \
            return 1;                                                           \
        }                                                                       \
    } while (0)

static int vi_smoke(void) {
    int master = posix_openpt(O_RDWR | O_NOCTTY | O_NONBLOCK);
    if (master < 0)
        return 11;
    unsigned int number = 0;
    int unlocked = 0;
    if (ioctl(master, TIOCGPTN, &number) < 0)
        return 12;
    char path[32];
    snprintf(path, sizeof(path), "/dev/pts/%u", number);
    errno = 0;
    int locked_slave = open(path, O_RDWR | O_NOCTTY);
    if (locked_slave >= 0 || errno != EIO)
        return 13;
    if (ioctl(master, TIOCSPTLCK, &unlocked) < 0)
        return 14;
    int slave = open(path, O_RDWR | O_NOCTTY);
    if (slave < 0)
        return 15;
    struct winsize size = {.ws_row = 25, .ws_col = 80};
    if (ioctl(slave, TIOCSWINSZ, &size) < 0)
        return 16;
    int test_file = open("/tmp/vi-test", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (test_file < 0)
        return 17;
    close(test_file);

    pid_t child = fork();
    if (child < 0)
        return 18;
    if (child == 0) {
        close(master);
        dup2(slave, STDIN_FILENO);
        dup2(slave, STDOUT_FILENO);
        dup2(slave, STDERR_FILENO);
        close(slave);
        execl("/bin/busybox", "busybox", "vi", "/tmp/vi-test", (char *)0);
        _exit(127);
    }

    int raw_ready = 0;
    struct pollfd input = {.fd = master, .events = POLLIN};
    char output[1024];
    size_t output_length = 0;
    for (int attempt = 0; attempt < 300; attempt++) {
        struct termios current;
        if (tcgetattr(slave, &current) == 0 && !(current.c_lflag & ICANON)) {
            raw_ready = 1;
            break;
        }
        if (poll(&input, 1, 10) > 0) {
            ssize_t count = read(master, output, sizeof(output) - output_length);
            if (count > 0)
                output_length += (size_t)count;
        }
    }
    if (raw_ready) {
        static const char insert[] = "ihello";
        static const char save[] = ":wq\r";
        if (write(master, insert, sizeof(insert) - 1) != (ssize_t)(sizeof(insert) - 1))
            raw_ready = 0;
        poll(NULL, 0, 200);
        if (raw_ready && write(master, "\033", 1) != 1)
            raw_ready = 0;
        poll(NULL, 0, 200);
        if (raw_ready && write(master, save, sizeof(save) - 1) != (ssize_t)(sizeof(save) - 1))
            raw_ready = 0;
    }
    int status = 0;
    int exited = 0;
    for (int attempt = 0; raw_ready && attempt < 500; attempt++) {
        pid_t result = waitpid(child, &status, WNOHANG);
        if (result == child) {
            exited = 1;
            break;
        }
        if (poll(&input, 1, 10) > 0 && output_length < sizeof(output)) {
            ssize_t count = read(master, output + output_length, sizeof(output) - output_length);
            if (count > 0)
                output_length += (size_t)count;
        }
    }
    if (!exited) {
        output[output_length < sizeof(output) ? output_length : sizeof(output) - 1] = '\0';
        printf("vi output before timeout: %s\n", output);
        kill(child, SIGTERM);
        waitpid(child, &status, 0);
    }
    close(slave);
    close(master);
    if (!raw_ready)
        return 17;
    if (!exited)
        return 18;
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 0)
        return 19;
    int file = open("/tmp/vi-test", O_RDONLY);
    if (file < 0)
        return 20;
    char content[16] = {0};
    ssize_t length = read(file, content, sizeof(content));
    close(file);
    return length >= 5 && memcmp(content, "hello", 5) == 0 ? 0 : 21;
}

int main(int argc, char **argv) {
    if (argc > 1 && strcmp(argv[1], "vi") == 0) {
        int result = vi_smoke();
        if (result != 0)
            printf("ttydemo: vi failure stage=%d\n", result);
        CHECK(result == 0);
        puts("ttydemo: busybox vi PTY edit/save OK");
        return 0;
    }

    if (argc > 1 && strcmp(argv[1], "raw") == 0) {
        int input = open("/dev/tty", O_RDWR);
        CHECK(input >= 0);
        struct termios saved, raw;
        CHECK(tcgetattr(input, &saved) == 0);
        raw = saved;
        raw.c_lflag &= ~(ICANON | ECHO | ISIG);
        raw.c_cc[VMIN] = 1;
        raw.c_cc[VTIME] = 0;
        CHECK(tcsetattr(input, TCSANOW, &raw) == 0);
        puts("raw-ready");
        char byte = 0;
        CHECK(read(input, &byte, 1) == 1);
        CHECK(tcsetattr(input, TCSANOW, &saved) == 0);
        printf("raw-read=%c\n", byte);
        close(input);
        return 0;
    }

    int tty = open("/dev/tty", O_RDWR | O_NONBLOCK);
    CHECK(tty >= 0 && isatty(tty));
    struct winsize size = {0};
    CHECK(ioctl(tty, TIOCGWINSZ, &size) == 0 && size.ws_row > 0 && size.ws_col > 0);
    struct termios original;
    CHECK(tcgetattr(tty, &original) == 0);
    CHECK(fcntl(tty, F_GETFL) & O_NONBLOCK);
    CHECK(fcntl(tty, F_SETFL, fcntl(tty, F_GETFL) & ~O_NONBLOCK) == 0);
    CHECK(!(fcntl(tty, F_GETFL) & O_NONBLOCK));
    close(tty);

    int master = posix_openpt(O_RDWR | O_NOCTTY | O_NONBLOCK);
    CHECK(master >= 0);
    unsigned int number = 0;
    CHECK(ioctl(master, TIOCGPTN, &number) == 0);
    int unlocked = 0;
    CHECK(ioctl(master, TIOCSPTLCK, &unlocked) == 0);
    char path[32];
    snprintf(path, sizeof(path), "/dev/pts/%u", number);
    int slave = open(path, O_RDWR | O_NOCTTY);
    CHECK(slave >= 0 && isatty(slave));

    struct termios raw;
    CHECK(tcgetattr(slave, &raw) == 0);
    raw.c_iflag &= ~(IGNBRK | BRKINT | PARMRK | ISTRIP | INLCR | IGNCR | ICRNL | IXON);
    raw.c_oflag &= ~OPOST;
    raw.c_lflag &= ~(ECHO | ECHONL | ICANON | ISIG | IEXTEN);
    raw.c_cflag &= ~(CSIZE | PARENB);
    raw.c_cflag |= CS8;
    raw.c_cc[VMIN] = 0;
    raw.c_cc[VTIME] = 1;
    CHECK(tcsetattr(slave, TCSANOW, &raw) == 0);
    char buffer[16] = {0};
    CHECK(read(slave, buffer, sizeof(buffer)) == 0);

    raw.c_cc[VMIN] = 1;
    raw.c_cc[VTIME] = 0;
    CHECK(tcsetattr(slave, TCSANOW, &raw) == 0);
    int slave_flags = fcntl(slave, F_GETFL);
    CHECK(slave_flags >= 0);
    CHECK(fcntl(slave, F_SETFL, slave_flags | O_NONBLOCK) == 0);
    errno = 0;
    CHECK(read(slave, buffer, sizeof(buffer)) == -1 && errno == EAGAIN);
    CHECK(fcntl(slave, F_SETFL, slave_flags) == 0);
    CHECK(write(master, "in", 2) == 2);
    CHECK(read(slave, buffer, sizeof(buffer)) == 2 && memcmp(buffer, "in", 2) == 0);
    CHECK(write(slave, "out", 3) == 3);

    struct pollfd descriptor = {.fd = master, .events = POLLIN};
    CHECK(poll(&descriptor, 1, 1000) == 1 && (descriptor.revents & POLLIN));
    memset(buffer, 0, sizeof(buffer));
    CHECK(read(master, buffer, sizeof(buffer)) == 3 && memcmp(buffer, "out", 3) == 0);

    size.ws_row = 40;
    size.ws_col = 100;
    int foreground = (int)getpgrp();
    CHECK(foreground > 0);
    CHECK(ioctl(slave, TIOCSPGRP, &foreground) == 0);
    int reported_group = 0;
    CHECK(ioctl(master, TIOCGPGRP, &reported_group) == 0 && reported_group == foreground);
    CHECK(signal(SIGWINCH, on_winch) != SIG_ERR);
    CHECK(ioctl(slave, TIOCSWINSZ, &size) == 0);
    CHECK(received_winch);
    memset(&size, 0, sizeof(size));
    CHECK(ioctl(master, TIOCGWINSZ, &size) == 0 && size.ws_row == 40 && size.ws_col == 100);
    close(slave);
    descriptor.revents = 0;
    CHECK(poll(&descriptor, 1, 1000) == 1 && (descriptor.revents & POLLHUP));
    close(master);
    puts("ttydemo: termios + PTY + poll + winsize OK");
    return 0;
}
