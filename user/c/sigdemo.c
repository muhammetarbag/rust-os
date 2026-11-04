#define _GNU_SOURCE
#include <errno.h>
#include <setjmp.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static volatile sig_atomic_t got, info_signo, info_context, depth, nested_ok, segv_count, chld_count;
static volatile unsigned long segv_addr;
static sigjmp_buf env;

static void on_signal(int s) { got = s; }

static void on_info(int s, siginfo_t *info, void *context) {
    info_signo = info->si_signo;
    info_context = context != NULL && s == SIGUSR2;
}

static void on_nested(int s) {
    depth++;
    if (depth == 1) {
        raise(SIGUSR1);          /* işleyici içindeyken kendi sinyali bloklu: şimdi teslim edilmemeli */
        nested_ok = (depth == 1);
    }
}

static void on_segv(int s, siginfo_t *info, void *context) {
    segv_count++;
    segv_addr = (unsigned long)info->si_addr;
    siglongjmp(env, 1);
}

static void on_chld(int s) { chld_count++; }

static void install(int signo, void (*handler)(int), int flags) {
    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sa.sa_handler = handler;
    sa.sa_flags = flags;
    sigaction(signo, &sa, NULL);
}

static void install_info(int signo, void (*handler)(int, siginfo_t *, void *)) {
    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sa.sa_sigaction = handler;
    sa.sa_flags = SA_SIGINFO;
    sigaction(signo, &sa, NULL);
}

static void say(const char *text) {
    write(1, text, strlen(text));
}

static int basic(void) {
    install(SIGUSR1, on_signal, 0);
    raise(SIGUSR1);
    printf("basic: SIGUSR1 %s\n", got == SIGUSR1 ? "yakalandi" : "HATA");

    install_info(SIGUSR2, on_info);
    kill(getpid(), SIGUSR2);
    printf("info: signo=%d context=%s\n", info_signo, info_context ? "var" : "yok");

    sigset_t set;
    sigemptyset(&set);
    sigaddset(&set, SIGUSR1);
    got = 0;
    sigprocmask(SIG_BLOCK, &set, NULL);
    raise(SIGUSR1);
    printf("mask: bloklu iken %s\n", got == 0 ? "teslim edilmedi" : "HATA: teslim edildi");
    sigprocmask(SIG_UNBLOCK, &set, NULL);
    printf("mask: acilinca %s\n", got == SIGUSR1 ? "teslim edildi" : "HATA: gelmedi");

    install(SIGUSR1, on_nested, 0);
    raise(SIGUSR1);
    printf("nested: islerken ayni sinyal bloklu=%s, sonra toplam=%d\n", nested_ok ? "evet" : "HATA", depth);

    install(SIGUSR1, SIG_IGN, 0);
    got = 0;
    raise(SIGUSR1);
    printf("ign: yok sayilan sinyal %s\n", got == 0 ? "gelmedi" : "HATA");
    return 0;
}

static int alarm_test(void) {
    install(SIGALRM, on_signal, 0);
    got = 0;
    time_t start = time(NULL);
    alarm(1);
    int result = pause();
    printf("alarm: pause=%d errno=%s sinyal=%s gecen=%ld sn\n", result, errno == EINTR ? "EINTR" : "?", got == SIGALRM ? "SIGALRM" : "yok", (long)(time(NULL) - start));
    alarm(5);
    unsigned left = alarm(0);
    printf("alarm: iptal oncesi kalan=%u\n", left);
    got = 0;
    alarm(1);
    start = time(NULL);
    sleep(5);
    printf("alarm: sleep sinyalle bolundu=%s\n", time(NULL) - start < 4 ? "evet" : "HATA");
    return 0;
}

static int segv(void) {
    install_info(SIGSEGV, on_segv);
    for (int round = 0; round < 2; round++) {
        if (sigsetjmp(env, 1) == 0) {
            *(volatile int *)0x10 = 1;
            say("HATA: yazma basarili\n");
        } else {
            printf("segv: yakalandi (tur %d, adres=%#lx), devam ediliyor\n", round + 1, segv_addr);
        }
    }
    return 0;
}

static int restart(void) {
    int fds[2];
    pipe(fds);
    install(SIGALRM, on_signal, SA_RESTART);
    if (fork() == 0) {
        sleep(2);
        write(fds[1], "x", 1);
        _exit(0);
    }
    alarm(1);
    char c;
    ssize_t n = read(fds[0], &c, 1);
    printf("restart: SA_RESTART ile read=%zd sinyal=%s\n", n, got == SIGALRM ? "geldi" : "gelmedi");
    wait(NULL);
    install(SIGALRM, on_signal, 0);
    got = 0;
    if (fork() == 0) {
        sleep(2);
        write(fds[1], "y", 1);
        _exit(0);
    }
    alarm(1);
    n = read(fds[0], &c, 1);
    printf("restart: SA_RESTART olmadan read=%zd errno=%s\n", n, errno == EINTR ? "EINTR" : "?");
    wait(NULL);
    return 0;
}

static int ctrlc(void) {
    install(SIGINT, on_signal, 0);
    say("ctrlc: hazir\n");
    while (!got)
        pause();
    printf("ctrlc: Ctrl-C yakalandi (sinyal %d), calismaya devam\n", got);
    return 0;
}

static int pipe_test(int ignore) {
    int fds[2];
    pipe(fds);
    close(fds[0]);
    if (ignore)
        install(SIGPIPE, SIG_IGN, 0);
    ssize_t n = write(fds[1], "x", 1);
    printf("pipe: write=%zd errno=%s\n", n, errno == EPIPE ? "EPIPE" : "?");
    return 0;
}

static int chld(void) {
    install(SIGCHLD, on_chld, 0);
    pid_t child = fork();
    if (child == 0)
        _exit(7);
    int status = 0;
    waitpid(child, &status, 0);
    printf("chld: SIGCHLD sayisi=%d cikis=%d\n", chld_count, WEXITSTATUS(status));
    return 0;
}

/* Kesme yoluyla gelen sinyaller: sıkı bir döngü sırasında çocuk 100 kez SIGUSR1 yollar; yazmaçlar bozulmamalı. */
static unsigned long workload(void) {
    unsigned long sum = 1;
    for (unsigned long i = 1; i <= 20000000UL; i++)
        sum = sum * 31 + i;
    return sum;
}

static int preempt(void) {
    unsigned long expected = workload();
    install(SIGUSR1, on_signal, 0);
    pid_t parent = getpid();
    pid_t child = fork();
    if (child == 0) {
        for (int i = 0; i < 100; i++) {
            kill(parent, SIGUSR1);
            usleep(3000);
        }
        _exit(0);
    }
    unsigned long actual = 0;
    int rounds = 0;
    while (waitpid(child, NULL, WNOHANG) == 0) {
        actual = workload();
        rounds++;
        if (actual != expected)
            break;
    }
    printf("preempt: %d tur, sonuc %s\n", rounds, actual == expected || rounds == 0 ? "ayni" : "FARKLI");
    return 0;
}

int main(int argc, char **argv) {
    const char *mode = argc > 1 ? argv[1] : "basic";
    if (!strcmp(mode, "basic")) return basic();
    if (!strcmp(mode, "alarm")) return alarm_test();
    if (!strcmp(mode, "segv")) return segv();
    if (!strcmp(mode, "restart")) return restart();
    if (!strcmp(mode, "ctrlc")) return ctrlc();
    if (!strcmp(mode, "pipe")) return pipe_test(1);
    if (!strcmp(mode, "pipe-default")) return pipe_test(0);
    if (!strcmp(mode, "chld")) return chld();
    if (!strcmp(mode, "preempt")) return preempt();
    printf("kullanim: sigdemo basic|alarm|segv|restart|ctrlc|pipe|pipe-default|chld|preempt\n");
    return 2;
}
