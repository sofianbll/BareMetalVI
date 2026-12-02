#define IMAGE_BASE 0x140000000ull
#include "rt.h"
void f_1000(Cpu *c) { FUNC_PROLOGUE();
{ u64 a = (u64)(u32)r1, b = (u64)(u32)r2; u64 cin = 0; (void)cin; u64 r = (a - b) & 0xffffffffull;  F.k = FK_SUB; F.sz = 32; F.a = a; F.b = b; F.r = r; F.c = cin; }
if ((fl_sf(&F) != fl_of(&F))) goto L_14000100a;
{ u64 a = (u64)(u32)r1, b = (u64)(u32)r1; u64 cin = 0; (void)cin; u64 r = (a & b) & 0xffffffffull;  F.k = FK_LOGIC; F.sz = 32; F.a = a; F.b = b; F.r = r; F.c = cin; }
r0 = (u32)((u64)(u32)r8);
r4 += 8; SPILL(); return;
L_14000100a:;
{ u64 a = (u64)(u32)r2, b = (u64)(u32)r2; u64 cin = 0; (void)cin; u64 r = (a & b) & 0xffffffffull;  F.k = FK_LOGIC; F.sz = 32; F.a = a; F.b = b; F.r = r; F.c = cin; }
r0 = (u32)((u64)(u32)r9);
r4 += 8; SPILL(); return;
rt_trap("fell off end of function"); }
