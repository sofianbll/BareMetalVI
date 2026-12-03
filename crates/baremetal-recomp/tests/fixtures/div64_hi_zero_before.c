#define IMAGE_BASE 0x140000000ull
#include "rt.h"
void f_1000(Cpu *c) { FUNC_PROLOGUE();
{ u64 a = (u64)(u32)r2, b = (u64)(u32)r2; u64 cin = 0; (void)cin; u64 r = (a ^ b) & 0xffffffffull; r2 = (u32)(r); F.k = FK_LOGIC; F.sz = 32; F.a = a; F.b = b; F.r = r; F.c = cin; }
L_140001002:;
{ unsigned __int128 n = ((unsigned __int128)r2 << 64) | r0; u64 d = r1; if (!d || n / d > ~0ull) RT_DE(0x140001002ull, d != 0); r0 = (u64)(n / d); r2 = (u64)(n % d); }
r4 += 8; SPILL(); return;
rt_trap("fell off end of function"); }
void f_1002(Cpu *c) { FUNC_PROLOGUE();
goto L_140001002;
{ u64 a = (u64)(u32)r2, b = (u64)(u32)r2; u64 cin = 0; (void)cin; u64 r = (a ^ b) & 0xffffffffull; r2 = (u32)(r); F.k = FK_LOGIC; F.sz = 32; F.a = a; F.b = b; F.r = r; F.c = cin; }
L_140001002:;
{ unsigned __int128 n = ((unsigned __int128)r2 << 64) | r0; u64 d = r1; if (!d || n / d > ~0ull) RT_DE(0x140001002ull, d != 0); r0 = (u64)(n / d); r2 = (u64)(n % d); }
r4 += 8; SPILL(); return;
rt_trap("fell off end of function"); }
static void fb_1020(Cpu *c, int resume) { FUNC_PROLOGUE();
if (resume) switch (rt_resume_va - (u64)IMG + IMAGE_BASE) {
case 0x140001021ull: goto L_140001021;
case 0x140001024ull: goto L_140001024;
default: rt_trap("resume at an address this function has no entry for (continuing after a fault needs landing pads in the function)"); }
{ u64 v = r3; r4 -= 8; st64((u8*)r4, v); }
L_140001021:;
SPILL(); c->rip = (u64)H(0x140001021ull); __asm__ volatile("" ::: "memory");
{ unsigned __int128 n = ((unsigned __int128)r2 << 64) | r0; u64 d = r1; if (!d || n / d > ~0ull) RT_DE(0x140001021ull, d != 0); r0 = (u64)(n / d); r2 = (u64)(n % d); }
L_140001024:;
{ u64 v = ld64((u8*)r4); r4 += 8; r3 = v; }
r4 += 8; SPILL(); return;
rt_trap("fell off end of function"); }
void f_1020(Cpu *c) { RtFrame fr; rt_frame_enter(&fr, c); if (_setjmp(fr.jb)) { if (rt_resume_call) rt_resume_enter(c); fb_1020(c, 1); } else fb_1020(c, 0); rt_frame_leave(&fr); }
void pad_1020_1024(Cpu *c) { rt_resume(c->r, c->x, (u64)H(0x140001024ull), 0); }
static void fb_1040(Cpu *c, int resume) { FUNC_PROLOGUE();
if (resume) switch (rt_resume_va - (u64)IMG + IMAGE_BASE) {
case 0x140001041ull: goto L_140001041;
case 0x140001044ull: goto L_140001044;
default: rt_trap("resume at an address this function has no entry for (continuing after a fault needs landing pads in the function)"); }
{ u64 v = r3; r4 -= 8; st64((u8*)r4, v); }
L_140001041:;
SPILL(); c->rip = (u64)H(0x140001041ull); __asm__ volatile("" ::: "memory");
{ unsigned __int128 n = ((unsigned __int128)r2 << 64) | r0; u64 d = r0; if (!d || n / d > ~0ull) RT_DE(0x140001041ull, d != 0); r0 = (u64)(n / d); r2 = (u64)(n % d); }
L_140001044:;
{ u64 v = ld64((u8*)r4); r4 += 8; r3 = v; }
r4 += 8; SPILL(); return;
rt_trap("fell off end of function"); }
void f_1040(Cpu *c) { RtFrame fr; rt_frame_enter(&fr, c); if (_setjmp(fr.jb)) { if (rt_resume_call) rt_resume_enter(c); fb_1040(c, 1); } else fb_1040(c, 0); rt_frame_leave(&fr); }
void pad_1040_1044(Cpu *c) { rt_resume(c->r, c->x, (u64)H(0x140001044ull), 0); }
static void fb_1060(Cpu *c, int resume) { FUNC_PROLOGUE();
if (resume) switch (rt_resume_va - (u64)IMG + IMAGE_BASE) {
case 0x140001061ull: goto L_140001061;
case 0x140001064ull: goto L_140001064;
default: rt_trap("resume at an address this function has no entry for (continuing after a fault needs landing pads in the function)"); }
{ u64 v = r3; r4 -= 8; st64((u8*)r4, v); }
L_140001061:;
SPILL(); c->rip = (u64)H(0x140001061ull); __asm__ volatile("" ::: "memory");
{ unsigned __int128 n = ((unsigned __int128)r2 << 64) | r0; u64 d = r2; if (!d || n / d > ~0ull) RT_DE(0x140001061ull, d != 0); r0 = (u64)(n / d); r2 = (u64)(n % d); }
L_140001064:;
{ u64 v = ld64((u8*)r4); r4 += 8; r3 = v; }
r4 += 8; SPILL(); return;
rt_trap("fell off end of function"); }
void f_1060(Cpu *c) { RtFrame fr; rt_frame_enter(&fr, c); if (_setjmp(fr.jb)) { if (rt_resume_call) rt_resume_enter(c); fb_1060(c, 1); } else fb_1060(c, 0); rt_frame_leave(&fr); }
void pad_1060_1064(Cpu *c) { rt_resume(c->r, c->x, (u64)H(0x140001064ull), 0); }
static void fb_1080(Cpu *c, int resume) { FUNC_PROLOGUE();
if (resume) switch (rt_resume_va - (u64)IMG + IMAGE_BASE) {
case 0x140001081ull: goto L_140001081;
case 0x140001084ull: goto L_140001084;
default: rt_trap("resume at an address this function has no entry for (continuing after a fault needs landing pads in the function)"); }
{ u64 v = r3; r4 -= 8; st64((u8*)r4, v); }
L_140001081:;
SPILL(); c->rip = (u64)H(0x140001081ull); __asm__ volatile("" ::: "memory");
{ unsigned __int128 n = ((unsigned __int128)r2 << 64) | r0; u64 d = sld64((u8*)(r1 + (u64)(s64)0ll)); if (!d || n / d > ~0ull) RT_DE(0x140001081ull, d != 0); r0 = (u64)(n / d); r2 = (u64)(n % d); }
L_140001084:;
{ u64 v = ld64((u8*)r4); r4 += 8; r3 = v; }
r4 += 8; SPILL(); return;
rt_trap("fell off end of function"); }
void f_1080(Cpu *c) { RtFrame fr; rt_frame_enter(&fr, c); if (_setjmp(fr.jb)) { if (rt_resume_call) rt_resume_enter(c); fb_1080(c, 1); } else fb_1080(c, 0); rt_frame_leave(&fr); }
void pad_1080_1084(Cpu *c) { rt_resume(c->r, c->x, (u64)H(0x140001084ull), 0); }
void f_10a0(Cpu *c) { FUNC_PROLOGUE();
{ __int128 n = (__int128)(((unsigned __int128)r2 << 64) | r0); s64 d = (s64)r1; if (!d) RT_DE(0x1400010a0ull, d != 0); __int128 q = n / d; if (q > INT64_MAX || q < INT64_MIN) RT_DE(0x1400010a0ull, d != 0); r0 = (u64)(s64)q; r2 = (u64)(s64)(n % d); }
r4 += 8; SPILL(); return;
rt_trap("fell off end of function"); }
void f_10c0(Cpu *c) { FUNC_PROLOGUE();
{ u64 n = (r2 << 32) | (u32)r0; u64 d = (u64)(u32)r1; if (!d || n / d > 0xffffffffull) RT_DE(0x1400010c0ull, d != 0); r0 = (u32)(n / d); r2 = (u32)(n % d); }
r4 += 8; SPILL(); return;
rt_trap("fell off end of function"); }
