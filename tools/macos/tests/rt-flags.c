#include "rt.h"

/* A lifted-style loop with a join across different lazy flag records. */
void f_1000(Cpu *c) {
  FUNC_PROLOGUE();
L_1000:
  if (!r1) goto L_1030;
  if (r2 & 8) goto L_1020;
  if (r2 & 1) goto L_1010;
  { u64 a = r0, b = r2; u64 r = a + b; r0 = r; F.k = FK_ADD; F.sz = 64; F.a = a; F.b = b; F.r = r; F.c = 0; }
  goto L_1020;
L_1010:
  { u64 a = r0, b = r2; u64 r = a - b; r0 = r; F.k = FK_SUB; F.sz = 64; F.a = a; F.b = b; F.r = r; F.c = 0; }
L_1020:
  r8 = (r8 & ~0xffull) | (u8)fl_cf(&F);
  if (r2 & 2) goto L_1028;
  { u64 bit = r3 & 63; u64 v = r0; fl_set_cf(&F, (v >> bit) & 1); }
  goto L_102c;
L_1028:
  { u64 a = r0, b = r8, cin = fl_of(&F); u64 r = a + b + cin; int of = r < a || (cin && r == a); r0 = r; fl_set_of(&F, of); }
L_102c:
  r9 = (r9 & ~0xffull) | (u8)fl_of(&F);
  { u64 a = r0, b = r8; u64 cin = fl_cf(&F); u64 r = a + b + cin; r0 = r; F.k = FK_ADC; F.sz = 64; F.a = a; F.b = b; F.r = r; F.c = cin; }
  r10 = (r10 & ~0xffull) | (u8)fl_of(&F);
  r2 = r2 + r9;
  r1 = r1 - 1;
  goto L_1000;
L_1030:
  r4 += 8;
  SPILL();
}

#ifndef RT_FLAGS_BENCH
#include <assert.h>

static unsigned cases;

/* Keep the input opaque to the compiled runtime helpers, as at a join in a lifted function. */
static __attribute__((noinline)) void check(Fl f, u64 flags) {
  assert(fl_cf(&f) == (flags & 1) && fl_of(&f) == ((flags >> 3) & 1));
  for (int bit = 0; bit < 5; bit++) {
    for (int v = -1; v <= 1; v++) {
      Fl got = f;
      fl_set_flag(&got, bit, v);
      assert(got.k == FK_RAW && got.sz == f.sz && got.a == f.a && got.b == f.b && got.r == f.r);
      assert(got.c == ((flags & ~(1ull << bit)) | ((u64)(v != 0) << bit)));
    }
  }
  cases++;
}

static void check_result(Fl f, u64 sign, int cf, int of) {
  int parity = 1;
  for (int i = 0; i < 8; i++) parity ^= (f.r >> i) & 1;
  check(f, cf | (f.r == 0) << 1 | (u64)(f.r >= sign) << 2 | of << 3 | parity << 4);
}

/* Compute results and overflow in a wider type, independently of the lazy flag formulas. */
static void check_arithmetic(int kind, int bits, u64 a, u64 b, u64 cin) {
  u64 sign = 1ull << (bits - 1), mask = sign | (sign - 1);
  __int128 sa = (__int128)(a ^ sign) - sign, sb = (__int128)(b ^ sign) - sign;
  int sub = kind == FK_SUB || kind == FK_SBB;
  __int128 ur = sub ? (__int128)a - b - cin : (__int128)a + b + cin;
  __int128 sr = sub ? sa - sb - cin : sa + sb + cin;
  int cf = ur < 0 || ur > mask;
  int of = sr < -(__int128)sign || sr >= sign;
  check_result((Fl){kind, bits, a, b, (u64)ur & mask, cin}, sign, cf, of);
}

static __attribute__((noinline)) void check_ucomi(double a, double b, int relation) {
  /* Relations: less, equal, greater, unordered. COMISx/UCOMISx share these flag
   * results when invalid is masked, regardless of the previous lazy record. */
  const u64 flags[] = {1, 2, 0, 19};
  const unsigned jumps[] = {10, 10, 6, 9}; /* JP, JNP, JA, JBE in bits 0..3. */
  Fl f = {FK_ADD, 64, 1, 1, 2, 0};
  fl_set_ucomi(&f, a, b);
  unsigned taken = 0;
  if (fl_pf(&f)) taken |= 1;
  if (!fl_pf(&f)) taken |= 2;
  if (!fl_cf(&f) && !fl_zf(&f)) taken |= 4;
  if (fl_cf(&f) || fl_zf(&f)) taken |= 8;
  assert(taken == jumps[relation]);
  check(f, flags[relation]);
}

/* Compare IEEE binary encodings independently of the floating-point library. */
static int relation(u64 a, u64 b, u64 sign, u64 inf) {
  if ((a & ~sign) > inf || (b & ~sign) > inf) return 3;
  if (((a | b) & ~sign) == 0 || a == b) return 1;
  if ((a ^ b) & sign) return a & sign ? 0 : 2;
  return ((a < b) != !!(a & sign)) ? 0 : 2;
}

static void check_ucomi32(u32 a, u32 b) {
  const X128 v = { .d = { a, b } };
  check_ucomi(v.f[0], v.f[1], relation(a, b, 0x80000000u, 0x7f800000u));
}

int main(void) {
  check((Fl){0}, 0); /* freshly entered lifted function */
  for (int bits = 8; bits <= 64; bits *= 2) {
    u64 sign = 1ull << (bits - 1), mask = sign | (sign - 1);
    const u64 edges[] = {0, 1, 2, 0x7f, 0x80, 0xff, 0x100, sign - 2, sign - 1, sign, sign + 1, mask - 1, mask};
    unsigned n = bits == 8 ? 256 : sizeof edges / sizeof *edges;
    for (u64 raw = 0; raw < 32; raw++) check((Fl){FK_RAW, bits, mask, sign, 0, raw}, raw);
    for (unsigned i = 0; i < n; i++) {
      u64 a = bits == 8 ? i : edges[i];
      for (int cf = 0; cf <= 1; cf++) {
        /* INC/DEC use the prior CF, not an arithmetic input carry. */
        check_result((Fl){FK_INC, bits, a, 1, (a + 1) & mask, cf}, sign, cf, a == sign - 1);
        check_result((Fl){FK_DEC, bits, a, 1, (a - 1) & mask, cf}, sign, cf, a == sign);
      }
      for (unsigned j = 0; j < n; j++) {
        u64 b = bits == 8 ? j : edges[j];
        check_arithmetic(FK_ADD, bits, a, b, 0);
        check_arithmetic(FK_SUB, bits, a, b, 0);
        check_arithmetic(FK_ADC, bits, a, b, 0);
        check_arithmetic(FK_ADC, bits, a, b, 1);
        check_arithmetic(FK_SBB, bits, a, b, 0);
        check_arithmetic(FK_SBB, bits, a, b, 1);
        check_result((Fl){FK_LOGIC, bits, a, b, a ^ b, 0}, sign, 0, 0);
      }
    }
  }
  const u32 fp[] = {0, 0x80000000, 1, 0x80000001, 0x007fffff, 0x00800000, 0x3f800000, 0xbf800000,
                    0x7f800000, 0xff800000, 0x7fc12345, 0xff812345};
  for (unsigned i = 0; i < sizeof fp / sizeof *fp; i++)
    for (unsigned j = 0; j < sizeof fp / sizeof *fp; j++) check_ucomi32(fp[i], fp[j]);
  u64 seed = 0x9e3779b97f4a7c15ull;
  for (unsigned i = 0; i < 8192; i++) {
    seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
    check_ucomi32((u32)seed, (u32)(seed >> 32));
  }
  printf("rt-flags ok (%u states, 15 updates per state)\n", cases);
}
#endif
