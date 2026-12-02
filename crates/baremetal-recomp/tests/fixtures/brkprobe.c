/* A guest `int3` in lifted code (#28), without the game: a unit written by hand in the shape the lifter emits for
 * `mov esi, 7 ; int3 ; xor eax, eax ; add rax, rsi ; ret`, built with the real rt.h and rt_host.c.
 * Run by tools/macos/tests/rt-break.sh (arm64 only: rt_host.c reads the arm64 thread state). Own code. */
#define IMAGE_BASE 0x180000000ull
#include "rt.h"

#define SITE 0x180001001ull

__attribute__((noinline)) void f_1000(Cpu *c) { FUNC_PROLOGUE();
r6 = 7;
RT_INT3(SITE);
{ u64 a = (u64)(u32)r0, b = (u64)(u32)r0; r0 = (u32)(a ^ b); }
r0 += r6;
SPILL(); return; }

const RtEntry rt_table[] = { { 0x1000, f_1000, 0 } };
const unsigned rt_table_n = 1;

int main(int argc, char **argv) {
  static u8 image[0x2000];
  const char *mode = argc > 1 ? argv[1] : "";
  IMG = image;
  memcpy(image + 0x1001, "\xcc\x31\xc0", 3);
  Cpu cpu;
  memset(&cpu, 0, sizeof cpu);
  if (!strcmp(mode, "trap")) { f_1000(&cpu); return 0; } /* no host hook: rt_trap aborts */
  fprintf(stderr, "usage: brkprobe trap\n");
  return 2;
}
