#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static int failures;

static void check(const char *name, int ok) {
    printf("%s: %s\n", ok ? "ok" : "FAIL", name);
    if (!ok) failures++;
}

static long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static void on_alarm(int s) { (void)s; }

static void local_tests(void) {
    int p[2], q[2];
    char buf[16];
    struct pollfd fds[2];

    pipe(p);
    pipe(q);

    /* boş boruda zaman aşımı: 0 döner, süre doldu */
    fds[0] = (struct pollfd){p[0], POLLIN, 0};
    long start = now_ms();
    int r = poll(fds, 1, 50);
    long took = now_ms() - start;
    check("bos boru: poll(50ms) 0 dondu", r == 0 && fds[0].revents == 0);
    check("bos boru: zaman asimi 40-300 ms surdu", took >= 40 && took <= 300);

    /* sıfır zaman aşımı: bekleme yok */
    start = now_ms();
    r = poll(fds, 1, 0);
    check("poll(0) beklemeden 0 dondu", r == 0 && now_ms() - start < 30);

    /* veri varken POLLIN */
    write(p[1], "x", 1);
    r = poll(fds, 1, 1000);
    check("veri yazilinca poll 1 ve POLLIN", r == 1 && fds[0].revents == POLLIN);

    /* yazma ucu boşken POLLOUT */
    fds[1] = (struct pollfd){p[1], POLLOUT, 0};
    r = poll(&fds[1], 1, 0);
    check("yazma ucu POLLOUT", r == 1 && fds[1].revents == POLLOUT);

    /* select: okunabilir */
    fd_set rs, ws;
    FD_ZERO(&rs);
    FD_SET(p[0], &rs);
    struct timeval tv = {0, 0};
    r = select(p[0] + 1, &rs, NULL, NULL, &tv);
    check("select okunabilir 1", r == 1 && FD_ISSET(p[0], &rs));

    /* select: yazılabilir */
    FD_ZERO(&ws);
    FD_SET(p[1], &ws);
    r = select(p[1] + 1, NULL, &ws, NULL, &tv);
    check("select yazilabilir 1", r == 1 && FD_ISSET(p[1], &ws));

    read(p[0], buf, 1); /* boşalt */

    /* ppoll ve pselect zaman aşımı */
    struct timespec ts = {0, 30 * 1000000};
    fds[0] = (struct pollfd){p[0], POLLIN, 0};
    start = now_ms();
    r = ppoll(fds, 1, &ts, NULL);
    took = now_ms() - start;
    check("ppoll(30ms) bos boruda 0", r == 0 && took >= 20 && took <= 300);

    FD_ZERO(&rs);
    FD_SET(p[0], &rs);
    start = now_ms();
    r = pselect(p[0] + 1, &rs, NULL, NULL, &ts, NULL);
    took = now_ms() - start;
    check("pselect(30ms) bos boruda 0 ve kume temizlendi", r == 0 && !FD_ISSET(p[0], &rs) && took >= 20 && took <= 300);

    /* select zaman aşımı (timeval) */
    FD_ZERO(&rs);
    FD_SET(p[0], &rs);
    tv = (struct timeval){0, 40000};
    start = now_ms();
    r = select(p[0] + 1, &rs, NULL, NULL, &tv);
    took = now_ms() - start;
    check("select(40ms) bos boruda 0", r == 0 && took >= 30 && took <= 300);

    /* iki boru: yalnızca ikincisine yazılır */
    fds[0] = (struct pollfd){p[0], POLLIN, 0};
    fds[1] = (struct pollfd){q[0], POLLIN, 0};
    write(q[1], "y", 1);
    r = poll(fds, 2, 1000);
    check("iki boru: yalniz ikincisi hazir", r == 1 && fds[0].revents == 0 && fds[1].revents == POLLIN);
    read(q[0], buf, 1);

    /* büyük tanımlayıcı numarası: select kümesinin ikinci 64 bitlik sözcüğü */
    dup2(q[0], 70);
    write(q[1], "z", 1);
    FD_ZERO(&rs);
    FD_SET(70, &rs);
    tv = (struct timeval){1, 0};
    r = select(71, &rs, NULL, NULL, &tv);
    check("select fd 70 (ikinci sozcuk)", r == 1 && FD_ISSET(70, &rs));
    read(q[0], buf, 1);
    close(70);

    /* geçersiz tanımlayıcı */
    fds[0] = (struct pollfd){99, POLLIN, 0};
    r = poll(fds, 1, 0);
    check("gecersiz fd: POLLNVAL", r == 1 && fds[0].revents == POLLNVAL);
    FD_ZERO(&rs);
    FD_SET(99, &rs);
    errno = 0;
    r = select(100, &rs, NULL, NULL, &tv);
    check("select gecersiz fd: EBADF", r == -1 && errno == EBADF);
    fds[0] = (struct pollfd){-1, POLLIN, 0};
    r = poll(fds, 1, 0);
    check("negatif fd yok sayilir", r == 0 && fds[0].revents == 0);

    /* yazma ucu kapanınca okuma ucunda POLLHUP */
    close(q[1]);
    fds[0] = (struct pollfd){q[0], POLLIN, 0};
    r = poll(fds, 1, 1000);
    check("yazici kapaninca POLLHUP", r == 1 && (fds[0].revents & POLLHUP));
    check("... ve read 0 (dosya sonu)", read(q[0], buf, 1) == 0);

    /* okuma ucu kapanınca yazma ucunda POLLERR */
    close(p[0]);
    fds[0] = (struct pollfd){p[1], POLLOUT, 0};
    r = poll(fds, 1, 1000);
    check("okuyucu kapaninca POLLERR", r == 1 && (fds[0].revents & POLLERR));
    close(p[1]);
    close(q[0]);
}

static void wake_tests(void) {
    int p[2];
    char buf[8];
    pipe(p);

    /* çocuk 100 ms sonra yazar; ebeveyn sonsuz bekler ve uyanır */
    pid_t child = fork();
    if (child == 0) {
        struct timespec ts = {0, 100 * 1000000};
        nanosleep(&ts, NULL);
        write(p[1], "w", 1);
        _exit(0);
    }
    struct pollfd fd = {p[0], POLLIN, 0};
    long start = now_ms();
    int r = poll(&fd, 1, -1);
    long took = now_ms() - start;
    check("baska surecin yazmasi poll(-1)'i uyandirdi", r == 1 && fd.revents == POLLIN && took >= 80 && took <= 500);
    check("... ve veri dogru", read(p[0], buf, 8) == 1 && buf[0] == 'w');
    waitpid(child, NULL, 0);

    /* select(NULL zaman aşımı) de uyanır */
    child = fork();
    if (child == 0) {
        struct timespec ts = {0, 100 * 1000000};
        nanosleep(&ts, NULL);
        write(p[1], "s", 1);
        _exit(0);
    }
    fd_set rs;
    FD_ZERO(&rs);
    FD_SET(p[0], &rs);
    start = now_ms();
    r = select(p[0] + 1, &rs, NULL, NULL, NULL);
    took = now_ms() - start;
    check("select(NULL) baska surecin yazmasiyla uyandi", r == 1 && FD_ISSET(p[0], &rs) && took >= 80 && took <= 500);
    read(p[0], buf, 8);
    waitpid(child, NULL, 0);

    /* boru dolu: yazma ucu POLLOUT vermez, okuyan boşaltınca verir */
    int full[2];
    pipe(full);
    char chunk[512];
    memset(chunk, 'a', sizeof chunk);
    int total = 0;
    struct pollfd wfd = {full[1], POLLOUT, 0};
    while (poll(&wfd, 1, 0) == 1) {
        write(full[1], chunk, sizeof chunk);
        total += sizeof chunk;
        if (total > 1000000) break;
    }
    check("dolu boruda POLLOUT kesilir (4096 bayt kapasite)", total == 4096);
    child = fork();
    if (child == 0) {
        struct timespec ts = {0, 100 * 1000000};
        nanosleep(&ts, NULL);
        char sink[1024];
        read(full[0], sink, sizeof sink);
        _exit(0);
    }
    start = now_ms();
    r = poll(&wfd, 1, -1);
    took = now_ms() - start;
    check("okuyucu bosaltinca POLLOUT geldi", r == 1 && wfd.revents == POLLOUT && took >= 80 && took <= 500);
    waitpid(child, NULL, 0);
}

static void signal_test(void) {
    int p[2];
    pipe(p);
    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sa.sa_handler = on_alarm; /* SA_RESTART yok */
    sigaction(SIGALRM, &sa, NULL);
    struct pollfd fd = {p[0], POLLIN, 0};
    alarm(1);
    long start = now_ms();
    errno = 0;
    int r = poll(&fd, 1, -1);
    long took = now_ms() - start;
    check("SIGALRM poll'u EINTR ile kesti", r == -1 && errno == EINTR && took >= 800 && took <= 2500);
    fd_set rs;
    FD_ZERO(&rs);
    FD_SET(p[0], &rs);
    alarm(1);
    errno = 0;
    r = select(p[0] + 1, &rs, NULL, NULL, NULL);
    check("SIGALRM select'i EINTR ile kesti", r == -1 && errno == EINTR);
}

static void tty_test(void) {
    struct pollfd fd = {0, POLLIN, 0};
    int r = poll(&fd, 1, 300);
    printf("tty: ilk bekleme sonucu %d\n", r);
    fflush(stdout);
    long start = now_ms();
    r = poll(&fd, 1, 10000);
    long took = now_ms() - start;
    char line[64] = "";
    ssize_t n = 0;
    if (r == 1) n = read(0, line, sizeof line - 1);
    if (n > 0) line[n] = 0;
    printf("tty: ikinci bekleme %ld ms surdu\n", took);
    printf("tty: ikinci bekleme sonucu %d veri=%s", r, line);
}

static int connect_to(const char *ip, int port) {
    int s = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in a = {0};
    a.sin_family = AF_INET;
    a.sin_port = htons(port);
    inet_pton(AF_INET, ip, &a.sin_addr);
    if (connect(s, (struct sockaddr *)&a, sizeof a) < 0) return -1;
    return s;
}

/* Ana makine sunucusu: bağlantıda "ping\n" bekler, 600 ms sonra "pong\n" yollar, 300 ms sonra kapatır. */
static void tcp_test(const char *ip, int port) {
    int s = connect_to(ip, port);
    check("tcp: baglandi", s >= 0);
    if (s < 0) return;
    struct pollfd fd = {s, POLLOUT, 0};
    int r = poll(&fd, 1, 1000);
    check("tcp: bagli soket POLLOUT", r == 1 && fd.revents == POLLOUT);
    write(s, "ping\n", 5);
    fd.events = POLLIN;
    long start = now_ms();
    r = poll(&fd, 1, 200);
    check("tcp: karsi taraf susarken 200ms zaman asimi", r == 0 && now_ms() - start >= 180);
    start = now_ms();
    r = poll(&fd, 1, 5000);
    long took = now_ms() - start;
    char buf[32];
    int n = r == 1 ? read(s, buf, sizeof buf) : -1;
    check("tcp: cevap gelince POLLIN (select ile degil poll)", r == 1 && (fd.revents & POLLIN) && n == 5 && memcmp(buf, "pong\n", 5) == 0);
    check("tcp: cevap ~400ms icinde uyandirdi", took >= 200 && took <= 2500);
    /* karşı taraf kapatınca POLLIN + read 0 */
    r = poll(&fd, 1, 5000);
    n = r == 1 ? read(s, buf, sizeof buf) : -1;
    check("tcp: karsi taraf kapatinca POLLIN ve read 0", r == 1 && n == 0);
    close(s);
}

/* Dinleyici: ana makine bağlanır, "hello\n" yollar; sunucu select ile bekler, yankılar. */
static void listen_test(int port) {
    int l = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in a = {0};
    a.sin_family = AF_INET;
    a.sin_port = htons(port);
    bind(l, (struct sockaddr *)&a, sizeof a);
    listen(l, 4);
    printf("polldemo: dinliyor %d\n", port);
    fflush(stdout);
    struct pollfd fd = {l, POLLIN, 0};
    int r = poll(&fd, 1, 20000);
    check("dinleyici: baglanti gelince POLLIN", r == 1 && fd.revents == POLLIN);
    if (r != 1) return;
    int c = accept(l, NULL, NULL);
    fd_set rs;
    FD_ZERO(&rs);
    FD_SET(c, &rs);
    struct timeval tv = {10, 0};
    r = select(c + 1, &rs, NULL, NULL, &tv);
    char buf[32];
    int n = r == 1 ? read(c, buf, sizeof buf) : -1;
    check("dinleyici: select ile veri geldi", n == 6 && memcmp(buf, "hello\n", 6) == 0);
    write(c, buf, n);
    close(c);
    close(l);
}

int main(int argc, char **argv) {
    if (argc >= 2 && strcmp(argv[1], "tty") == 0) {
        tty_test();
        return 0;
    }
    if (argc >= 4 && strcmp(argv[1], "tcp") == 0) {
        tcp_test(argv[2], atoi(argv[3]));
    } else if (argc >= 3 && strcmp(argv[1], "listen") == 0) {
        listen_test(atoi(argv[2]));
    } else {
        local_tests();
        wake_tests();
        signal_test();
    }
    if (failures) {
        printf("polldemo: %d adim basarisiz\n", failures);
        return 1;
    }
    printf("polldemo: tum adimlar basarili\n");
    return 0;
}
