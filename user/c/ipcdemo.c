#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/epoll.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static int failures;

static void check(const char *name, int ok) {
    if (!ok) {
        fprintf(stderr, "FAIL: %s errno=%d\n", name, errno);
        failures++;
    }
}

static int read_path(const char *path, char *buffer, size_t capacity) {
    int fd = open(path, O_RDONLY);
    if (fd < 0) return -1;
    ssize_t count = read(fd, buffer, capacity - 1);
    close(fd);
    if (count < 0) return -1;
    buffer[count] = 0;
    return (int)count;
}

static int write_all(int fd, const void *buffer, size_t length) {
    const char *bytes = buffer;
    size_t written = 0;
    while (written < length) {
        ssize_t count = write(fd, bytes + written, length - written);
        if (count <= 0) return -1;
        written += (size_t)count;
    }
    return 0;
}

static int read_all(int fd, void *buffer, size_t length) {
    char *bytes = buffer;
    size_t received = 0;
    while (received < length) {
        ssize_t count = read(fd, bytes + received, length - received);
        if (count <= 0) return -1;
        received += (size_t)count;
    }
    return 0;
}

static int proc_test(void) {
    char buffer[8192];
    int ok = 0;
    unsigned uptime_seconds, uptime_fraction, idle_seconds, idle_fraction;
    check("proc meminfo", read_path("/proc/meminfo", buffer, sizeof buffer) > 0 && strstr(buffer, "MemTotal:") && strstr(buffer, "MemFree:"));
    ok++;
    check("proc uptime", read_path("/proc/uptime", buffer, sizeof buffer) > 0
        && sscanf(buffer, "%u.%2u %u.%2u", &uptime_seconds, &uptime_fraction, &idle_seconds, &idle_fraction) == 4);
    ok++;
    check("proc cpuinfo", read_path("/proc/cpuinfo", buffer, sizeof buffer) > 0 && strstr(buffer, "processor") && strstr(buffer, "vendor_id"));
    ok++;
    check("proc mounts", read_path("/proc/mounts", buffer, sizeof buffer) > 0 && strstr(buffer, "proc /proc proc rw 0 0"));
    ok++;
    check("proc status", read_path("/proc/self/status", buffer, sizeof buffer) > 0 && strstr(buffer, "Uid:") && strstr(buffer, "Gid:"));
    ok++;
    check("proc stat", read_path("/proc/self/stat", buffer, sizeof buffer) > 0 && strstr(buffer, "(c-ipcdemo)"));
    ok++;
    check("proc cmdline", read_path("/proc/self/cmdline", buffer, sizeof buffer) > 0 && strstr(buffer, "c-ipcdemo"));
    ok++;
    check("proc maps", read_path("/proc/self/maps", buffer, sizeof buffer) > 0 && strstr(buffer, "r-xp") && strstr(buffer, "rw-p"));
    ok++;
    struct stat stat_buffer;
    char target[64] = {0};
    ssize_t target_length = readlink("/proc/self", target, sizeof target - 1);
    check("proc self symlink", lstat("/proc/self", &stat_buffer) == 0 && S_ISLNK(stat_buffer.st_mode)
        && target_length > 0 && strstr(target, "/proc/"));
    if (!failures) printf("proc: ok=%d\n", ok);
    return failures == 0 ? 0 : 1;
}

static int pair_test(void) {
    int pair[2];
    char sent[65536], received[65536];
    memset(sent, 'p', sizeof sent);
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, pair) < 0) return 1;
    pid_t child = fork();
    if (child == 0) {
        close(pair[0]);
        int good = read_all(pair[1], received, sizeof received) == 0
            && write_all(pair[1], sent, sizeof sent) == 0;
        shutdown(pair[1], SHUT_WR);
        _exit(good ? 0 : 1);
    }
    close(pair[1]);
    int good = write_all(pair[0], sent, sizeof sent) == 0
        && read_all(pair[0], received, sizeof received) == 0;
    char byte;
    good = good && read(pair[0], &byte, 1) == 0;
    int status = 0;
    waitpid(child, &status, 0);
    close(pair[0]);
    good = good && WIFEXITED(status) && WEXITSTATUS(status) == 0;
    check("socketpair full duplex and EOF", good);
    if (good) puts("pair: cift_yon=1 eof=1");
    return !good;
}

static int unix_stream_test(void) {
    const char *path = "/tmp/i3-stream.sock";
    struct sockaddr_un address = {.sun_family = AF_UNIX};
    strncpy(address.sun_path, path, sizeof address.sun_path - 1);
    int listener = socket(AF_UNIX, SOCK_STREAM, 0);
    if (listener < 0 || bind(listener, (struct sockaddr *)&address, sizeof address) < 0 || listen(listener, 4) < 0) {
        check("unix stream bind/listen", 0);
        return 1;
    }
    pid_t child = fork();
    if (child == 0) {
        close(listener);
        int client = socket(AF_UNIX, SOCK_STREAM, 0);
        int good = client >= 0 && connect(client, (struct sockaddr *)&address, sizeof address) == 0;
        char block[8192];
        memset(block, 's', sizeof block);
        for (int i = 0; good && i < 128; i++) good = write_all(client, block, sizeof block) == 0;
        if (good) good = shutdown(client, SHUT_WR) == 0;
        char reply[2];
        if (good) good = read_all(client, reply, sizeof reply) == 0 && memcmp(reply, "ok", 2) == 0;
        close(client);
        _exit(good ? 0 : 1);
    }
    int connection = accept(listener, NULL, NULL);
    size_t received = 0;
    int good = connection >= 0;
    char block[8192];
    while (good) {
        ssize_t count = read(connection, block, sizeof block);
        if (count == 0) break;
        if (count < 0) {
            good = 0;
            break;
        }
        received += (size_t)count;
    }
    good = good && received == 1024 * 1024 && write_all(connection, "ok", 2) == 0;
    close(connection);
    close(listener);
    int status = 0;
    waitpid(child, &status, 0);
    good = good && WIFEXITED(status) && WEXITSTATUS(status) == 0;
    check("unix stream flow, shutdown and EOF", good);
    if (good) puts("unix-stream: akis=1 eof=1 shutdown=1");
    return !good;
}

static int unix_dgram_test(void) {
    struct sockaddr_un receiver = {.sun_family = AF_UNIX};
    struct sockaddr_un sender = {.sun_family = AF_UNIX};
    strncpy(receiver.sun_path, "/tmp/i3-dgram-b.sock", sizeof receiver.sun_path - 1);
    strncpy(sender.sun_path, "/tmp/i3-dgram-a.sock", sizeof sender.sun_path - 1);
    int receive_fd = socket(AF_UNIX, SOCK_DGRAM, 0);
    int send_fd = socket(AF_UNIX, SOCK_DGRAM, 0);
    int good = receive_fd >= 0 && send_fd >= 0
        && bind(receive_fd, (struct sockaddr *)&receiver, sizeof receiver) == 0
        && bind(send_fd, (struct sockaddr *)&sender, sizeof sender) == 0;
    for (int i = 0; good && i < 5; i++) {
        char message[2] = {(char)('0' + i), '\n'};
        good = sendto(send_fd, message, sizeof message, 0, (struct sockaddr *)&receiver, sizeof receiver) == sizeof message;
    }
    for (int i = 0; good && i < 5; i++) {
        char message[8] = {0};
        struct sockaddr_un source;
        socklen_t source_length = sizeof source;
        ssize_t count = recvfrom(receive_fd, message, sizeof message, 0, (struct sockaddr *)&source, &source_length);
        good = count == 2 && message[0] == '0' + i && strcmp(source.sun_path, sender.sun_path) == 0;
    }
    close(send_fd);
    close(receive_fd);
    check("unix datagram order and source address", good);
    if (good) puts("unix-dgram: adet=5 sira=1");
    return !good;
}

static int eof_epipe_test(void) {
    signal(SIGPIPE, SIG_IGN);
    int pair[2];
    int good = socketpair(AF_UNIX, SOCK_STREAM, 0, pair) == 0;
    if (good) {
        close(pair[1]);
        errno = 0;
        good = write(pair[0], "x", 1) == -1 && errno == EPIPE;
        close(pair[0]);
    }
    int half[2];
    good = good && socketpair(AF_UNIX, SOCK_STREAM, 0, half) == 0;
    if (good) {
        good = shutdown(half[0], SHUT_WR) == 0;
        char byte;
        good = good && read(half[1], &byte, 1) == 0;
        close(half[0]);
        close(half[1]);
    }
    check("unix EPIPE and EOF", good);
    if (good) puts("epipe: epipe=1 eof=1");
    return !good;
}

static int epoll_pipe_test(int edge) {
    int pair[2], epfd = -1;
    struct epoll_event event = {.events = EPOLLIN | (edge ? EPOLLET : 0), .data.u64 = 123};
    struct epoll_event output;
    char byte;
    int repeated = -2, fresh = -2;
    int good = pipe(pair) == 0 && (epfd = epoll_create1(0)) >= 0
        && epoll_ctl(epfd, EPOLL_CTL_ADD, pair[0], &event) == 0
        && write(pair[1], "x", 1) == 1
        && epoll_wait(epfd, &output, 1, 1000) == 1 && output.data.u64 == 123;
    if (good) {
        repeated = epoll_wait(epfd, &output, 1, 30);
        good = edge ? repeated == 0 : repeated == 1;
        read(pair[0], &byte, 1);
        if (edge) {
            write(pair[1], "y", 1);
            fresh = epoll_wait(epfd, &output, 1, 1000);
            good = good && fresh == 1;
        } else {
            fresh = epoll_wait(epfd, &output, 1, 30);
            good = good && fresh == 0;
        }
    }
    if (!good) fprintf(stderr, "FAIL: epoll pipe edge=%d repeated=%d fresh=%d errno=%d\n", edge, repeated, fresh, errno);
    close(pair[0]);
    close(pair[1]);
    if (epfd >= 0) close(epfd);
    return !good;
}

static int epoll_unix_test(void) {
    int pair[2], epfd = -1;
    struct epoll_event event = {.events = EPOLLIN | EPOLLET | EPOLLONESHOT, .data.u64 = 9};
    struct epoll_event output;
    int good = socketpair(AF_UNIX, SOCK_STREAM, 0, pair) == 0
        && (epfd = epoll_create1(0)) >= 0
        && epoll_ctl(epfd, EPOLL_CTL_ADD, pair[0], &event) == 0
        && write(pair[1], "x", 1) == 1
        && epoll_wait(epfd, &output, 1, 1000) == 1
        && epoll_wait(epfd, &output, 1, 30) == 0
        && epoll_ctl(epfd, EPOLL_CTL_MOD, pair[0], &event) == 0
        && epoll_wait(epfd, &output, 1, 1000) == 1;
    check("epoll unix ET and oneshot", good);
    if (good) puts("epoll-unix: et=1 oneshot=1");
    close(pair[0]);
    close(pair[1]);
    if (epfd >= 0) close(epfd);
    return !good;
}

static int epoll_tcp_test(const char *ip, int port) {
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in address = {.sin_family = AF_INET, .sin_port = htons(port)};
    inet_pton(AF_INET, ip, &address.sin_addr);
    int good = fd >= 0 && connect(fd, (struct sockaddr *)&address, sizeof address) == 0;
    int epfd = epoll_create1(0);
    struct epoll_event event = {.events = EPOLLOUT, .data.u64 = 1};
    struct epoll_event output;
    good = good && epfd >= 0 && epoll_ctl(epfd, EPOLL_CTL_ADD, fd, &event) == 0
        && epoll_wait(epfd, &output, 1, 1000) == 1
        && write_all(fd, "hello\n", 6) == 0;
    event.events = EPOLLIN | EPOLLET;
    good = good && epoll_ctl(epfd, EPOLL_CTL_MOD, fd, &event) == 0;
    char received[16] = {0};
    size_t total = 0;
    while (good && total < 8) {
        if (epoll_wait(epfd, &output, 1, 5000) != 1) {
            good = 0;
            break;
        }
        ssize_t count = read(fd, received + total, sizeof received - total);
        if (count <= 0) {
            good = 0;
            break;
        }
        total += (size_t)count;
    }
    good = good && total == 8 && memcmp(received, "bir\niki\n", 8) == 0;
    close(fd);
    if (epfd >= 0) close(epfd);
    check("epoll TCP receives two edge events", good);
    if (good) puts("epoll-tcp: ok=1");
    return !good;
}

static int hold_test(unsigned seconds) {
    struct timespec delay = {.tv_sec = seconds};
    nanosleep(&delay, NULL);
    puts("hold: bitti");
    return 0;
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    int result = 0;
    if (strcmp(argv[1], "proc") == 0) result = proc_test();
    else if (strcmp(argv[1], "pair") == 0) result = pair_test();
    else if (strcmp(argv[1], "unix_stream") == 0) result = unix_stream_test();
    else if (strcmp(argv[1], "unix_dgram") == 0) result = unix_dgram_test();
    else if (strcmp(argv[1], "eof_epipe") == 0) result = eof_epipe_test();
    else if (strcmp(argv[1], "epoll_lt") == 0) result = epoll_pipe_test(0) ? 1 : (puts("epoll-lt: ok=1"), 0);
    else if (strcmp(argv[1], "epoll_et") == 0) result = epoll_pipe_test(1) ? 1 : (puts("epoll-et: ok=1"), 0);
    else if (strcmp(argv[1], "epoll_unix") == 0) result = epoll_unix_test();
    else if (strcmp(argv[1], "epoll_tcp") == 0 && argc >= 4) result = epoll_tcp_test(argv[2], atoi(argv[3]));
    else if (strcmp(argv[1], "hold") == 0 && argc >= 3) result = hold_test((unsigned)atoi(argv[2]));
    else return 2;
    if (failures) result = 1;
    return result;
}
