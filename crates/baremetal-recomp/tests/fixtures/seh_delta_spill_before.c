#define IMAGE_BASE 0x140000000ull
#include "rt.h"
void f_100(Cpu *c);
void pad_100_125(Cpu *c);
const RtEntry rt_table[] = {
  { 0x100, f_100, 0 },
  { 0x125, pad_100_125, 1 },
};
const unsigned rt_table_n = 2;
#ifdef RT_FIXED_BASE
const u64 rt_fixed_base = IMAGE_BASE;
#endif
static void fb_100(Cpu *c, int resume) { FUNC_PROLOGUE();
if (resume) switch (rt_resume_va - (u64)IMG + IMAGE_BASE) {
case 0x140000109ull: goto L_140000109;
case 0x140000111ull: goto L_140000111;
case 0x140000119ull: goto L_140000119;
case 0x140000125ull: goto L_140000125;
default: rt_trap("resume at an address this function has no entry for (continuing after a fault needs landing pads in the function)"); }
{ u64 a = r4, b = 0x8ull; u64 cin = 0; (void)cin; u64 r = (a - b) & ~0ull; r4 = r; F.k = FK_SUB; F.sz = 64; F.a = a; F.b = b; F.r = r; F.c = cin; }
{ u64 a = r1, b = r1; u64 cin = 0; (void)cin; u64 r = (a & b) & ~0ull;  F.k = FK_LOGIC; F.sz = 64; F.a = a; F.b = b; F.r = r; F.c = cin; }
if (!fl_zf(&F)) goto L_140000111;
L_140000109:;
SPILL(); c->rip = (u64)H(0x140000109ull); __asm__ volatile("" ::: "memory");
r0 = ld64((u8*)(r4 + (u64)(s64)-65536ll));
L_140000111:;
SPILL(); c->rip = (u64)H(0x140000111ull); __asm__ volatile("" ::: "memory");
r2 = ld64((u8*)(r4 + (u64)(s64)-32768ll));
L_140000119:;
SPILL(); c->rip = (u64)H(0x140000119ull); __asm__ volatile("" ::: "memory");
r10 = sld64((u8*)(r8 + (u64)(s64)0ll));
{ u64 a = r11, b = 0x1ull; u64 cin = 0; (void)cin; u64 r = (a + b) & ~0ull; r11 = r; F.k = FK_ADD; F.sz = 64; F.a = a; F.b = b; F.r = r; F.c = cin; }
{ u64 a = (u64)(u8)r1, b = 0x2ull; u64 cin = 0; (void)cin; u64 r = (a & b) & 0xffull;  F.k = FK_LOGIC; F.sz = 8; F.a = a; F.b = b; F.r = r; F.c = cin; }
if (!fl_zf(&F)) goto L_140000111;
L_140000125:;
{ u64 a = r4, b = 0x8ull; u64 cin = 0; (void)cin; u64 r = (a + b) & ~0ull; r4 = r; F.k = FK_ADD; F.sz = 64; F.a = a; F.b = b; F.r = r; F.c = cin; }
r4 += 8; SPILL(); return;
rt_trap("fell off end of function"); }
void f_100(Cpu *c) { RtFrame fr; rt_frame_enter(&fr, c); if (_setjmp(fr.jb)) { if (rt_resume_call) rt_resume_enter(c); fb_100(c, 1); } else fb_100(c, 0); rt_frame_leave(&fr); }
void pad_100_125(Cpu *c) { rt_resume(c->r, c->x, (u64)H(0x140000125ull), 0); }
