// x86Sim (GitHub issue #231): a SIGSEGV handler that edits the context, as a managed runtime's (IL2CPP's) null check
// does, while a conservative GC suspends and reads the faulting threads.
// Each worker runs NCOPY copies of a small routine (each its own code: the first runs of a copy are the translator's
// cold path, later ones its translated code) that loads from address 0xca (a field of a null object). The handler checks
// what XNU gives it (pc of the load, si_addr / far 0xca, x10 = 0, the routine's NZCV) and then, by round:
//   skip      pc += 4, and x1 / x2 / x19 / d8 / NZCV changed: the routine must see every change
//   redirect  pc = the routine's recovery label (x11), as a runtime that turns the fault into an exception
//   suspended skip, after asking the collector thread to thread_suspend / thread_get_state / thread_set_state (the
//             same state back) / thread_resume this thread while it is inside the handler: the ucontext still wins
// Meanwhile the collector thread suspends every worker in a loop, reads its registers (thread_get_state
// ARM_THREAD_STATE64), checks that the sp is in the worker's stack and that the worker's root (a value it keeps in x21
// inside the routine and on its stack all the time) is in its registers or between sp and the stack's top, writes the
// state back (thread_set_state) every other time, and resumes it.
// Usage: sigctxgc.sim [rounds=12] [workers=3] [modes=7: a bit per mode] [gc=2: 0 none, 1 read, 2 read + write back]. Prints "sigctxgc: ok ..." and exits 0 when nothing went wrong.
// Built on Linux like the other probes (build/mac-build-arm64-tests.sh); run: tests/arm64/run.sh sigctxgc.sim
#include <mach/mach.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define NCOPY 256
#define STRIDE 128
#define MAGIC 0x5a17c0de0badf00dull
#define K1 0x1111222233334444ull
#define K2 0x5555666677778888ull
#define K3 0x99990000aaaabbbbull
#define K4 0x0123456789abcdefull

// routine(out): x0 = out[8]. Offsets: the faulting ldur at FAULT_OFF, x21 holds MAGIC in [ROOT_LO, ROOT_HI).
//  0 stp x19, x20, [sp, #-48]!     4 stp x21, x22, [sp, #16]    8 str d8, [sp, #32]
// 12 movz/movk x21 = MAGIC (4)    28 mov x9, x0                 32 mov x10, #0
// 36 adr x11, recover            40 mov x1, #0   44 mov x2, #0  48 mov x19, #0  52 fmov d8, xzr  56 mov x12, #0
// 60 cmp x10, #1 (NZCV: C set, Z clear)
// 64 ldur x1, [x10, #0xca]   <- faults
// 68 b done
// 72 recover: mov x12, #1
// 76 done: cset w3, eq           80 fmov x4, d8
// 84 stp x1, x2, [x9]            88 stp x19, x3, [x9, #16]     92 stp x4, x12, [x9, #32]   96 str x21, [x9, #48]
// 100 ldr d8, [sp, #32]          104 ldp x21, x22, [sp, #16]   108 ldp x19, x20, [sp], #48 112 ret
#define FAULT_OFF 64
#define RECOVER_OFF 72
#define ROOT_LO 28
#define ROOT_HI 104
__asm__(
    ".text\n.p2align 7\n.globl _routines\n_routines:\n"
    ".rept 256\n"
    "0: stp x19, x20, [sp, #-48]!\n stp x21, x22, [sp, #16]\n str d8, [sp, #32]\n"
    " movz x21, #0xf00d\n movk x21, #0x0bad, lsl #16\n movk x21, #0xc0de, lsl #32\n movk x21, #0x5a17, lsl #48\n"
    " mov x9, x0\n mov x10, #0\n adr x11, 1f\n mov x1, #0\n mov x2, #0\n mov x19, #0\n fmov d8, xzr\n mov x12, #0\n"
    " cmp x10, #1\n ldur x1, [x10, #0xca]\n b 2f\n"
    "1: mov x12, #1\n"
    "2: cset w3, eq\n fmov x4, d8\n stp x1, x2, [x9]\n stp x19, x3, [x9, #16]\n stp x4, x12, [x9, #32]\n str x21, [x9, #48]\n"
    " ldr d8, [sp, #32]\n ldp x21, x22, [sp, #16]\n ldp x19, x20, [sp], #48\n ret\n"
    " .p2align 7\n"
    ".endr\n"
    ".globl _routines_end\n_routines_end:\n");
extern char routines[], routines_end[];

#define MAXW 16
struct worker {
    pthread_t th;
    _Atomic(mach_port_t) port;
    uintptr_t lo, hi;
    _Atomic int ready;
    _Atomic unsigned long faults, reads;
    _Atomic int last_mode;  // the mode the handler used last
    _Atomic int done;       // its rounds are over (it waits for g_stop)
};
static struct worker w[MAXW];
static int nw = 3, rounds = 12, modes = 7, gc = 2;
static _Atomic int g_mode;  // 0 skip, 1 redirect, 2 suspended skip
static _Atomic int g_stop, g_errors;
static _Atomic unsigned long g_checked_regs, g_checked_stack, g_inside;
// mode 2: the handler's request to the collector
static _Atomic(mach_port_t) g_req;
static semaphore_t g_req_done;

#define FAIL(...) do { if (atomic_fetch_add(&g_errors, 1) < 20) { fprintf(stderr, "sigctxgc: FAIL "); fprintf(stderr, __VA_ARGS__); fputc('\n', stderr); } } while (0)

static int in_routines(uint64_t pc, uint64_t *off) {
    if (pc < (uint64_t)routines || pc >= (uint64_t)routines_end) return 0;
    *off = (pc - (uint64_t)routines) % STRIDE;
    return 1;
}

// One read of a suspended (or running, inside the handler) worker: its sp in its stack, its root visible
static void inspect(struct worker *k, mach_port_t port, int write_back) {
    arm_thread_state64_t st;
    mach_msg_type_number_t cnt = ARM_THREAD_STATE64_COUNT;
    kern_return_t kr = thread_get_state(port, ARM_THREAD_STATE64, (thread_state_t)&st, &cnt);
    if (kr) { FAIL("thread_get_state %d", kr); return; }
    const uint64_t sp = arm_thread_state64_get_sp(st), pc = arm_thread_state64_get_pc(st);
    if (sp < k->lo || sp >= k->hi) { FAIL("sp %#llx outside the worker's stack %#lx-%#lx (pc %#llx)", sp, k->lo, k->hi, pc); return; }
    uint64_t off;
    if (in_routines(pc, &off) && off >= ROOT_LO && off < ROOT_HI) {
        atomic_fetch_add(&g_inside, 1);
        if (st.__x[21] != MAGIC) FAIL("pc %#llx (routine +%llu): x21 %#llx, not the root", pc, off, st.__x[21]);
        if (st.__x[10] != 0) FAIL("pc %#llx (routine +%llu): x10 %#llx, not 0", pc, off, st.__x[10]);
    }
    int found = 0;
    for (int r = 0; r < 29 && !found; r++) found = st.__x[r] == MAGIC;
    if (found) atomic_fetch_add(&g_checked_regs, 1);
    for (uint64_t a = sp & ~7ull; !found && a + 8 <= k->hi; a += 8) found = *(volatile uint64_t *)a == MAGIC;
    if (!found) FAIL("root not in the registers or the stack from sp %#llx (pc %#llx)", sp, pc);
    else atomic_fetch_add(&g_checked_stack, 1);
    if (write_back) {
        kr = thread_set_state(port, ARM_THREAD_STATE64, (thread_state_t)&st, ARM_THREAD_STATE64_COUNT);
        if (kr) FAIL("thread_set_state %d", kr);
    }
    atomic_fetch_add(&k->reads, 1);
}

static struct worker *self_worker(void) {
    mach_port_t me = pthread_mach_thread_np(pthread_self());
    for (int i = 0; i < nw; i++) if (w[i].port == me) return &w[i];
    return NULL;
}

static void handler(int sig, siginfo_t *si, void *ucv) {
    ucontext_t *uc = ucv;
    mcontext_t mc = uc->uc_mcontext;
    const uint64_t pc = arm_thread_state64_get_pc(mc->__ss);
    uint64_t off;
    if (sig != SIGSEGV && sig != SIGBUS) { FAIL("signal %d", sig); _exit(3); }
    if (!in_routines(pc, &off) || off != FAULT_OFF) {
        fprintf(stderr, "sigctxgc: FAIL fault outside the routine: pc %#llx addr %p\n", pc, si->si_addr);
        _exit(3);
    }
    if ((uint64_t)si->si_addr != 0xca) FAIL("si_addr %p, not 0xca", si->si_addr);
    if (mc->__es.__far != 0xca) FAIL("far %#llx, not 0xca", mc->__es.__far);
    if (mc->__ss.__x[10] != 0 || mc->__ss.__x[21] != MAGIC) FAIL("x10 %#llx x21 %#llx in the handler's context", mc->__ss.__x[10], mc->__ss.__x[21]);
    if (((mc->__ss.__cpsr >> 28) & 0xf) != 0x8) FAIL("NZCV %#x, not N (cmp 0, 1)", (mc->__ss.__cpsr >> 28) & 0xf);
    struct worker *k = self_worker();
    if (k) atomic_fetch_add(&k->faults, 1);
    const int mode = atomic_load(&g_mode);
    if (k) atomic_store(&k->last_mode, mode);
    if (mode == 2 && k) {  // the collector suspends and reads this thread while it is in the handler
        mach_port_t z = 0;
        while (!atomic_compare_exchange_weak(&g_req, &z, k->port)) { z = 0; usleep(50); }
        semaphore_wait(g_req_done);
    }
    if (mode == 1) {
        arm_thread_state64_set_pc_fptr(mc->__ss, (void *)mc->__ss.__x[11]);
        return;
    }
    arm_thread_state64_set_pc_fptr(mc->__ss, (void *)(pc + 4));
    mc->__ss.__x[1] = K1;
    mc->__ss.__x[2] = K2;
    mc->__ss.__x[19] = K3;
    mc->__ss.__cpsr = (mc->__ss.__cpsr & ~0xf0000000u) | 0x40000000u;  // Z
    memcpy(&mc->__ns.__v[8], &(uint64_t){K4}, 8);
}

static void *worker_main(void *p) {
    struct worker *k = p;
    volatile uint64_t keep = MAGIC;  // the root, on the stack the whole time
    k->hi = (uintptr_t)pthread_get_stackaddr_np(pthread_self());
    k->lo = k->hi - pthread_get_stacksize_np(pthread_self());
    k->port = pthread_mach_thread_np(pthread_self());
    k->ready = 1;
    uint64_t out[8];
    for (int r = 0; r < rounds && !g_stop; r++) {
        // the collector sets the mode (by phase); every worker runs each copy once per round
        for (int c = 0; c < NCOPY; c++) {
            memset(out, 0xee, sizeof out);
            ((void (*)(uint64_t *))(routines + (size_t)c * STRIDE))(out);
            const int m = atomic_load(&k->last_mode);
            if (out[6] != MAGIC) FAIL("copy %d: x21 %#llx after the fault", c, out[6]);
            if (m == 1) {
                if (out[5] != 1) FAIL("redirect: copy %d did not resume at the recovery label (x12 %llu)", c, out[5]);
            } else {
                if (out[0] != K1 || out[1] != K2 || out[2] != K3 || out[3] != 1 || out[4] != K4)
                    FAIL("skip (mode %d): copy %d saw x1 %#llx x2 %#llx x19 %#llx Z %llu d8 %#llx", m, c, out[0], out[1], out[2], out[3], out[4]);
            }
        }
    }
    if (keep != MAGIC) FAIL("root changed");
    k->done = 1;
    while (!g_stop) usleep(1000);
    return NULL;
}

int main(int argc, char **argv) {
    if (argc > 1) rounds = atoi(argv[1]);
    if (argc > 2) nw = atoi(argv[2]);
    if (argc > 3) modes = (int)strtol(argv[3], NULL, 0) & 7;
    if (argc > 4) gc = atoi(argv[4]);
    if (!modes) modes = 1;
    if (nw < 1) nw = 1;
    if (nw > MAXW) nw = MAXW;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (routines_end - routines != NCOPY * STRIDE) { fprintf(stderr, "sigctxgc: routine copies are %ld bytes\n", (long)(routines_end - routines)); return 2; }
    semaphore_create(mach_task_self(), &g_req_done, SYNC_POLICY_FIFO, 0);
    struct sigaction sa = {0};
    sa.sa_sigaction = handler;
    sa.sa_flags = SA_SIGINFO;
    sigaction(SIGSEGV, &sa, NULL);
    sigaction(SIGBUS, &sa, NULL);
    // the mode changes every 300 collections (all workers at once): skip, redirect, suspended skip
    for (int i = 0; i < nw; i++) pthread_create(&w[i].th, NULL, worker_main, &w[i]);
    for (int i = 0; i < nw; i++) while (!w[i].ready) usleep(100);
    unsigned long cycles = 0;
    int phase = -1;
    for (;;) {
        if (cycles % 300 == 0) {
            do phase++; while (!(modes & (1 << (phase % 3))));
            atomic_store(&g_mode, phase % 3);
        }
        // a request from a handler (mode 2): suspend, read, write back, resume that thread
        mach_port_t q = atomic_exchange(&g_req, 0);
        if (q) {
            struct worker *k = NULL;
            for (int i = 0; i < nw; i++) if (w[i].port == q) k = &w[i];
            if (k && thread_suspend(q) == 0) { inspect(k, q, 1); thread_resume(q); }
            else FAIL("thread_suspend of a thread in its handler");
            semaphore_signal(g_req_done);
        }
        // a stop-the-world collection of every worker (they stay alive until g_stop)
        if (gc) {
            for (int i = 0; i < nw; i++) if (thread_suspend(w[i].port)) FAIL("thread_suspend");
            for (int i = 0; i < nw; i++) inspect(&w[i], w[i].port, gc > 1 && (cycles & 1));
            for (int i = 0; i < nw; i++) thread_resume(w[i].port);
        } else usleep(200);
        cycles++;
        int all = 1;
        for (int i = 0; i < nw; i++) all &= atomic_load(&w[i].done);
        if (all || atomic_load(&g_errors) > 50) break;
    }
    g_stop = 1;
    for (int i = 0; i < nw; i++) {
        while (!atomic_load(&w[i].done)) {  // after too many errors: let a handler waiting in mode 2 go
            if (atomic_exchange(&g_req, 0)) semaphore_signal(g_req_done);
            usleep(100);
        }
        pthread_join(w[i].th, NULL);
    }
    unsigned long faults = 0, reads = 0;
    for (int i = 0; i < nw; i++) faults += w[i].faults, reads += w[i].reads;
    printf("sigctxgc: %s: %lu faults handled, %lu collections, %lu reads (%lu inside the routine, root in registers %lu, found %lu), %d errors\n",
           g_errors ? "FAILED" : "ok", faults, cycles, reads, g_inside, g_checked_regs, g_checked_stack, g_errors);
    return g_errors ? 1 : 0;
}
