/* A guest `int3` in lifted code (#28), without the game: a unit written by hand in the shape the lifter emits for
 * `mov esi, 7 ; int3 ; xor eax, eax ; add rax, rsi ; ret`, built with the real rt.h and rt_host.c.
 * Run by tools/macos/tests/rt-break.sh (arm64 only: rt_host.c reads the arm64 thread state). Own code. */
#define IMAGE_BASE 0x180000000ull
#include "rt.h"
#include <pthread.h>

#define SITE 0x180001001ull

__attribute__((noinline)) void f_1000(Cpu *c) { FUNC_PROLOGUE();
r6 = 7;
RT_INT3(SITE);
{ u64 a = (u64)(u32)r0, b = (u64)(u32)r0; r0 = (u32)(a ^ b); }
r0 += r6;
SPILL(); return; }

/* An `int3` with no code lifted after it: the lifter emits RT_INT3_LAST, which never asks the host. */
__attribute__((noinline)) void f_2000(Cpu *c) { FUNC_PROLOGUE();
RT_INT3_LAST(0x180002001ull);
SPILL(); return; }

const RtEntry rt_table[] = { { 0x1000, f_1000, 0 } };
const unsigned rt_table_n = 1;

static u8 image[0x2000];
static int answer, calls;

/* What the host's hook sees: the host address of the int3, and its answer. */
static int hook(u64 va) {
  __atomic_add_fetch(&calls, 1, __ATOMIC_RELAXED);
  if (va != (u64)image + 0x1001) { fprintf(stderr, "hook: wrong address %#llx\n", (unsigned long long)va); exit(1); }
  return answer;
}

/* Calls f_1000 and checks what the code after the int3 did: the register set before it survives, the xor ran. */
static int run_once(void) {
  Cpu cpu;
  memset(&cpu, 0, sizeof cpu);
  cpu.r[0] = 99;
  f_1000(&cpu);
  return cpu.r[0] == 7;
}

static void *worker(void *ok) {
  for (int i = 0; i < 1000; i++) if (!run_once()) __atomic_store_n((int *)ok, 0, __ATOMIC_RELAXED);
  return 0;
}

int main(int argc, char **argv) {
  const char *mode = argc > 1 ? argv[1] : "";
  IMG = image;
  memcpy(image + 0x1001, "\xcc\x31\xc0", 3);
  if (!strcmp(mode, "trap")) { run_once(); return 0; } /* no hook: rt_trap aborts */
  rt_break_install(hook);
  if (!strcmp(mode, "deny")) { answer = 0; run_once(); return 0; } /* the hook says stop: rt_trap aborts */
  answer = 1;
  if (!strcmp(mode, "last")) { /* the hook would say yes, but it is not asked: the process stops at the site */
    Cpu cpu;
    memset(&cpu, 0, sizeof cpu);
    f_2000(&cpu);
    return 0;
  }
  if (!strcmp(mode, "allow")) { /* the hook says go on: f_1000 returns 7 = the xor ran, r6 survived */
    if (!run_once() || calls != 1) { fprintf(stderr, "allow: result or call count wrong (calls %d)\n", calls); return 1; }
    return 0;
  }
  if (!strcmp(mode, "threads")) { /* the lifted code runs on many threads at once */
    pthread_t t[8];
    int ok = 1;
    for (int i = 0; i < 8; i++) pthread_create(&t[i], 0, worker, &ok);
    for (int i = 0; i < 8; i++) pthread_join(t[i], 0);
    if (!ok || calls != 8000) { fprintf(stderr, "threads: ok %d, calls %d\n", ok, calls); return 1; }
    return 0;
  }
  fprintf(stderr, "usage: brkprobe trap|deny|last|allow|threads\n");
  return 2;
}
