#include <pthread.h>
#include <fcntl.h>
#include <errno.h>
#include <signal.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#define THREADS 4
#define ITEMS 5000
#define QUEUE_CAPACITY 1
#define FUTEX_WAIT 0
#define FUTEX_WAKE 1
#define FUTEX_REQUEUE 3
#define FUTEX_PRIVATE_FLAG 128

static pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t not_empty = PTHREAD_COND_INITIALIZER;
static pthread_cond_t not_full = PTHREAD_COND_INITIALIZER;
static long counter;
static long queue[QUEUE_CAPACITY];
static int queue_count;
static long consumed;
static int consumer_done;
static int ids_ok;
static int tls_ok;
static int thread_pids[THREADS];
static int thread_tids[THREADS];
static _Thread_local int tls_value;
static atomic_int smp_ready;
static atomic_int smp_go;
static atomic_uint smp_mask;
static int close_fd;
static atomic_int requeue_ready;
static atomic_int requeue_source;
static atomic_int requeue_target;
static atomic_int requeue_done;
static atomic_int requeue_errors;
static atomic_int signal_ready;
static volatile sig_atomic_t signal_count;

struct worker_arg {
    int index;
    int loops;
};

static long current_tid(void)
{
    return syscall(SYS_gettid);
}

static void *id_worker(void *arg)
{
    struct worker_arg *worker = arg;
    thread_pids[worker->index] = (int)getpid();
    thread_tids[worker->index] = (int)current_tid();
    return 0;
}

static void *tls_worker(void *arg)
{
    struct worker_arg *worker = arg;
    tls_value = (int)current_tid();
    for (volatile int i = 0; i < 50000; ++i)
        sched_yield();
    if (tls_value == (int)current_tid())
        __atomic_fetch_add(&tls_ok, 1, __ATOMIC_RELAXED);
    return 0;
}

static void *mutex_worker(void *arg)
{
    struct worker_arg *worker = arg;
    for (int i = 0; i < worker->loops; ++i) {
        pthread_mutex_lock(&mutex);
        ++counter;
        pthread_mutex_unlock(&mutex);
    }
    return 0;
}

static void *producer(void *arg)
{
    struct worker_arg *worker = arg;
    for (int value = 1; value <= worker->loops; ++value) {
        pthread_mutex_lock(&mutex);
        while (queue_count == QUEUE_CAPACITY)
            pthread_cond_wait(&not_full, &mutex);
        queue[0] = value;
        queue_count = 1;
        pthread_cond_signal(&not_empty);
        pthread_mutex_unlock(&mutex);
    }
    pthread_mutex_lock(&mutex);
    consumer_done = 1;
    pthread_cond_broadcast(&not_empty);
    pthread_mutex_unlock(&mutex);
    return 0;
}

static void *consumer(void *arg)
{
    (void)arg;
    for (;;) {
        pthread_mutex_lock(&mutex);
        while (queue_count == 0 && !consumer_done)
            pthread_cond_wait(&not_empty, &mutex);
        if (queue_count == 0 && consumer_done) {
            pthread_mutex_unlock(&mutex);
            break;
        }
        consumed += queue[0];
        queue_count = 0;
        pthread_cond_signal(&not_full);
        pthread_mutex_unlock(&mutex);
    }
    return 0;
}

static void *join_worker(void *arg)
{
    struct worker_arg *worker = arg;
    return (void *)(intptr_t)((worker->index + 1) * 10);
}

static void *close_fd_worker(void *arg)
{
    (void)arg;
    close(close_fd);
    return 0;
}

static void *chdir_worker(void *arg)
{
    (void)arg;
    return (void *)(intptr_t)(chdir("/tmp") != 0);
}

static void *requeue_worker(void *arg)
{
    (void)arg;
    struct timespec timeout = { .tv_sec = 2 };
    atomic_fetch_add_explicit(&requeue_ready, 1, memory_order_release);
    long result = syscall(SYS_futex, &requeue_source,
                         FUTEX_WAIT | FUTEX_PRIVATE_FLAG, 0, &timeout, 0, 0);
    if (result == 0)
        atomic_fetch_add_explicit(&requeue_done, 1, memory_order_relaxed);
    else
        atomic_fetch_add_explicit(&requeue_errors, 1, memory_order_relaxed);
    return 0;
}

static void signal_handler(int signal_number)
{
    if (signal_number == SIGUSR1)
        ++signal_count;
}

static void *signal_worker(void *arg)
{
    (void)arg;
    atomic_store_explicit(&signal_ready, 1, memory_order_release);
    while (!signal_count)
        sched_yield();
    return 0;
}

static void *smp_worker(void *arg)
{
    (void)arg;
    atomic_fetch_add_explicit(&smp_ready, 1, memory_order_release);
    while (!atomic_load_explicit(&smp_go, memory_order_acquire))
        sched_yield();
    for (int i = 0; i < 300000; ++i) {
        if ((i & 255) == 0) {
            unsigned cpu = 0;
            if (syscall(309, &cpu, 0, 0) == 0)
                atomic_fetch_or_explicit(&smp_mask, 1u << cpu, memory_order_relaxed);
        }
    }
    return 0;
}

static int start_threads(pthread_t threads[THREADS], struct worker_arg args[THREADS],
                         void *(*entry)(void *), int loops)
{
    for (int i = 0; i < THREADS; ++i) {
        args[i] = (struct worker_arg){ .index = i, .loops = loops };
        int error = pthread_create(&threads[i], 0, entry, &args[i]);
        if (error) {
            printf("FAIL: pthread_create=%d\n", error);
            return -1;
        }
    }
    return 0;
}

static int join_threads(pthread_t threads[THREADS], void *values[THREADS])
{
    for (int i = 0; i < THREADS; ++i) {
        int error = pthread_join(threads[i], values ? &values[i] : 0);
        if (error) {
            printf("FAIL: pthread_join=%d\n", error);
            return -1;
        }
    }
    return 0;
}

static int run_ids(void)
{
    pthread_t threads[THREADS];
    struct worker_arg args[THREADS];
    if (start_threads(threads, args, id_worker, 0) || join_threads(threads, 0))
        return 1;
    ids_ok = thread_pids[0] > 0;
    for (int i = 0; i < THREADS; ++i) {
        if (thread_pids[i] != thread_pids[0] || thread_tids[i] <= 0)
            ids_ok = 0;
        for (int j = 0; j < i; ++j)
            if (thread_tids[i] == thread_tids[j])
                ids_ok = 0;
    }
    printf("ids: pid=%d tidler=%d\n", (int)getpid(), ids_ok ? THREADS : 0);
    return ids_ok ? 0 : 1;
}

static int run_tls(void)
{
    pthread_t threads[THREADS];
    struct worker_arg args[THREADS];
    tls_ok = 0;
    if (start_threads(threads, args, tls_worker, 0) || join_threads(threads, 0))
        return 1;
    printf("tls: hepsi_kendi=%d\n", tls_ok == THREADS);
    return tls_ok == THREADS ? 0 : 1;
}

static int run_mutex(int loops)
{
    pthread_t threads[THREADS];
    struct worker_arg args[THREADS];
    counter = 0;
    if (start_threads(threads, args, mutex_worker, loops) || join_threads(threads, 0))
        return 1;
    printf("mutex: toplam=%ld\n", counter);
    return counter == (long)THREADS * loops ? 0 : 1;
}

static int run_cond(int items)
{
    pthread_t threads[2];
    struct worker_arg producer_arg = { .index = 0, .loops = items };
    pthread_mutex_lock(&mutex);
    queue_count = 0;
    consumed = 0;
    consumer_done = 0;
    pthread_mutex_unlock(&mutex);
    if (pthread_create(&threads[0], 0, producer, &producer_arg)
        || pthread_create(&threads[1], 0, consumer, 0)) {
        puts("FAIL: pthread_create cond");
        return 1;
    }
    if (pthread_join(threads[0], 0) || pthread_join(threads[1], 0)) {
        puts("FAIL: pthread_join cond");
        return 1;
    }
    long expected = (long)items * (items + 1) / 2;
    printf("cond: tuketilen=%d toplam=%ld\n", items, consumed);
    return consumed == expected ? 0 : 1;
}

static int run_join(void)
{
    pthread_t threads[THREADS];
    struct worker_arg args[THREADS];
    void *values[THREADS];
    if (start_threads(threads, args, join_worker, 0) || join_threads(threads, values))
        return 1;
    int ok = 1;
    for (int i = 0; i < THREADS; ++i)
        ok &= (intptr_t)values[i] == (i + 1) * 10;
    printf("join: degerler=%ld,%ld,%ld,%ld\n", (long)(intptr_t)values[0],
           (long)(intptr_t)values[1], (long)(intptr_t)values[2], (long)(intptr_t)values[3]);
    return ok ? 0 : 1;
}

static int run_fd(void)
{
    int pipes[2];
    pthread_t thread;
    if (pipe(pipes)) {
        puts("FAIL: fd setup");
        return 1;
    }
    close_fd = pipes[0];
    if (pthread_create(&thread, 0, close_fd_worker, 0) || pthread_join(thread, 0)) {
        puts("FAIL: fd thread");
        return 1;
    }
    int shared = fcntl(pipes[0], F_GETFD) == -1;
    close(pipes[1]);
    printf("fd: paylasim=%d\n", shared);
    return shared ? 0 : 1;
}

static int run_fs(void)
{
    char original[256];
    char current[256];
    pthread_t thread;
    if (!getcwd(original, sizeof(original))
        || pthread_create(&thread, 0, chdir_worker, 0)) {
        puts("FAIL: fs setup");
        return 1;
    }
    void *result;
    if (pthread_join(thread, &result) || result || !getcwd(current, sizeof(current))) {
        puts("FAIL: fs thread");
        return 1;
    }
    int shared = !strcmp(current, "/tmp");
    chdir(original);
    printf("fs: paylasim=%d\n", shared);
    return shared ? 0 : 1;
}

static int run_requeue(void)
{
    pthread_t threads[2];
    atomic_store(&requeue_ready, 0);
    atomic_store(&requeue_source, 0);
    atomic_store(&requeue_target, 0);
    atomic_store(&requeue_done, 0);
    atomic_store(&requeue_errors, 0);
    if (pthread_create(&threads[0], 0, requeue_worker, 0)
        || pthread_create(&threads[1], 0, requeue_worker, 0)) {
        puts("FAIL: requeue create");
        return 1;
    }
    while (atomic_load_explicit(&requeue_ready, memory_order_acquire) != 2)
        sched_yield();
    int moved = 0;
    for (int attempt = 0; attempt < 100000 && moved < 2; ++attempt) {
        long result = syscall(SYS_futex, &requeue_source,
                             FUTEX_REQUEUE | FUTEX_PRIVATE_FLAG, 0, 2,
                             &requeue_target, 0);
        if (result < 0) {
            puts("FAIL: futex requeue");
            return 1;
        }
        moved += (int)result;
        sched_yield();
    }
    atomic_store_explicit(&requeue_target, 1, memory_order_release);
    long woken = syscall(SYS_futex, &requeue_target,
                         FUTEX_WAKE | FUTEX_PRIVATE_FLAG, 2, 0, 0, 0);
    if (pthread_join(threads[0], 0) || pthread_join(threads[1], 0)) {
        puts("FAIL: requeue join");
        return 1;
    }
    int ok = moved == 2 && woken == 2 && atomic_load(&requeue_done) == 2
        && atomic_load(&requeue_errors) == 0;
    printf("requeue: tasinan=%d uyandirilan=%ld\n", moved, woken);
    return ok ? 0 : 1;
}

static int run_futex_errors(void)
{
    atomic_int word = 0;
    errno = 0;
    long mismatch = syscall(SYS_futex, &word, FUTEX_WAIT | FUTEX_PRIVATE_FLAG,
                            1, 0, 0, 0);
    int mismatch_ok = mismatch == -1 && errno == EAGAIN;
    struct timespec timeout = { .tv_nsec = 20 * 1000 * 1000 };
    errno = 0;
    long timed_out = syscall(SYS_futex, &word, FUTEX_WAIT | FUTEX_PRIVATE_FLAG,
                             0, &timeout, 0, 0);
    int timeout_ok = timed_out == -1 && errno == ETIMEDOUT;
    printf("futex: mismatch=%d timeout=%d\n", mismatch_ok, timeout_ok);
    return mismatch_ok && timeout_ok ? 0 : 1;
}

static int run_signal(void)
{
    pthread_t thread;
    signal_ready = 0;
    signal_count = 0;
    signal(SIGUSR1, signal_handler);
    if (pthread_create(&thread, 0, signal_worker, 0)) {
        puts("FAIL: signal create");
        return 1;
    }
    while (!atomic_load_explicit(&signal_ready, memory_order_acquire))
        sched_yield();
    int sent = pthread_kill(thread, SIGUSR1);
    if (pthread_join(thread, 0)) {
        puts("FAIL: signal join");
        return 1;
    }
    int ok = sent == 0 && signal_count == 1;
    printf("signal: thread=%d\n", ok);
    return ok ? 0 : 1;
}

static int run_smp(void)
{
    pthread_t threads[THREADS];
    struct worker_arg args[THREADS];
    atomic_store(&smp_ready, 0);
    atomic_store(&smp_go, 0);
    atomic_store(&smp_mask, 0);
    if (start_threads(threads, args, smp_worker, 0))
        return 1;
    while (atomic_load_explicit(&smp_ready, memory_order_acquire) != THREADS)
        sched_yield();
    atomic_store_explicit(&smp_go, 1, memory_order_release);
    if (join_threads(threads, 0))
        return 1;
    unsigned mask = atomic_load(&smp_mask);
    int diversity = __builtin_popcount(mask);
    printf("smp: cpucesitliligi=%d\n", diversity);
    return diversity >= 2 ? 0 : 1;
}

int main(int argc, char **argv)
{
    if (argc != 2) {
        puts("FAIL: mode required");
        return 1;
    }
    if (!strcmp(argv[1], "ids"))
        return run_ids();
    if (!strcmp(argv[1], "tls"))
        return run_tls();
    if (!strcmp(argv[1], "mutex"))
        return run_mutex(250000);
    if (!strcmp(argv[1], "cond"))
        return run_cond(ITEMS);
    if (!strcmp(argv[1], "join"))
        return run_join();
    if (!strcmp(argv[1], "fd"))
        return run_fd();
    if (!strcmp(argv[1], "fs"))
        return run_fs();
    if (!strcmp(argv[1], "requeue"))
        return run_requeue();
    if (!strcmp(argv[1], "futex"))
        return run_futex_errors();
    if (!strcmp(argv[1], "signal"))
        return run_signal();
    if (!strcmp(argv[1], "smp"))
        return run_smp();
    if (!strcmp(argv[1], "stress")) {
        counter = 0;
        if (run_cond(20000) != 0)
            return 1;
        printf("stress: tutarli=%d\n", consumed == 20000L * 20001 / 2);
        return consumed == 20000L * 20001 / 2 ? 0 : 1;
    }
    puts("FAIL: unknown mode");
    return 1;
}
