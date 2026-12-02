/* Exactness check for the NEON fast paths in rt_vec.h (-DRT_NEON_HELPERS): every fast path must give the
 * same bits as its scalar helper (<name>_scalar) for every input. Inputs: edge values (signed zeros,
 * denormals, infinities, quiet and signalling NaNs with payloads, limits, values that overflow or cancel
 * in an FMA), random bits and random normal values.
 * Each FPCR setting in `fpcrs` repeats the float checks: rounding modes, flush-to-zero, default NaN, and
 * alternate handling (AH, with FIZ) where the core has it (FEAT_AFP; elsewhere those bits read as zero).
 * Prints one line per helper with its case count; any mismatch prints the inputs and exits 1. */
#define IMAGE_BASE 0x140000000ull
#include "rt.h"
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>

static u64 rng = 0x9E3779B97F4A7C15ull;
static u64 next64(void) { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17; return rng; }
static u32 next32(void) { return (u32)(next64() >> 16); }

static const u32 edge_f[] = {
  0x00000000, 0x80000000, 0x00000001, 0x80000001, 0x007fffff, 0x807fffff, 0x00800000, 0x80800000,
  0x3f800000, 0xbf800000, 0x3f800001, 0x3f7fffff, 0x40000000, 0xc0000000, 0x3effffff, 0x33800000,
  0x7f7fffff, 0xff7fffff, 0x7f000000, 0x7e800000, 0x7f800000, 0xff800000,
  0x7fc00000, 0xffc00000, 0x7fc00001, 0xffc12345, 0x7f800001, 0xff800001, 0x7fa00000, 0x7fbfffff,
  0x00400000, 0x0000ffff, 0x1f800000, 0x5f800000, 0x3f000000, 0x4b000000, 0x4b800000, 0xcb7fffff,
  0x477fe000, 0x477ff000, 0x38800000, 0x387fc000, 0x33000000, 0x33000001, 0xc77fefff, 0x7e7fffff,
};
static const u64 edge_d[] = {
  0, 0x8000000000000000ull, 1, 0x8000000000000001ull, 0x000fffffffffffffull, 0x0010000000000000ull,
  0x3ff0000000000000ull, 0xbff0000000000000ull, 0x3ff0000000000001ull, 0x3fefffffffffffffull,
  0x7fefffffffffffffull, 0xffefffffffffffffull, 0x7fe0000000000000ull, 0x7ff0000000000000ull,
  0xfff0000000000000ull, 0x7ff8000000000000ull, 0xfff8000000000000ull, 0x7ff8000000000001ull,
  0x7ff0000000000001ull, 0xfff4000000000000ull, 0x0008000000000000ull, 0x3ca0000000000000ull,
};
#define NEF (sizeof edge_f / sizeof edge_f[0])
#define NED (sizeof edge_d / sizeof edge_d[0])

/* One float lane: an edge value, random bits, or a random value of moderate size. */
static u32 lane_f(void) {
  u32 k = next32() % 8;
  if (k < 3) return edge_f[next32() % NEF];
  if (k < 5) return next32();
  return (next32() & 0x80000000u) | ((100 + next32() % 56) << 23) | (next32() & 0x7fffff);
}
static u64 lane_d(void) {
  u32 k = next32() % 8;
  if (k < 3) return edge_d[next32() % NED];
  if (k < 5) return next64();
  return (next64() & 0x8000000000000000ull) | ((u64)(1000 + next32() % 48) << 52) | (next64() & 0xfffffffffffffull);
}
static X128 vec_f(void) { X128 r; for (int k = 0; k < 4; k++) r.d[k] = lane_f(); return r; }
static X128 vec_d(void) { X128 r; for (int k = 0; k < 2; k++) r.q[k] = lane_d(); return r; }
/* c close to -(a*b), so the FMA cancels to a small or zero result. */
static X128 cancel_f(X128 a, X128 b) { X128 c; for (int k = 0; k < 4; k++) { c.f[k] = -(a.f[k] * b.f[k]); if (next32() & 1) c.d[k] ^= next32() & 3; } return c; }
static X128 cancel_d(X128 a, X128 b) { X128 c; for (int k = 0; k < 2; k++) { c.g[k] = -(a.g[k] * b.g[k]); if (next32() & 1) c.q[k] ^= next32() & 3; } return c; }

static long fails;
static long counts[32];
static const char *names[32];
static void check(int id, const char *name, X128 fast, X128 want, const X128 *in, int nin, int arg) {
  counts[id]++; names[id] = name;
  if (fast.q[0] == want.q[0] && fast.q[1] == want.q[1]) return;
  if (fails++ < 20) {
    printf("MISMATCH %s arg=%d fast=%016llx%016llx want=%016llx%016llx in:", name, arg,
           (unsigned long long)fast.q[1], (unsigned long long)fast.q[0], (unsigned long long)want.q[1], (unsigned long long)want.q[0]);
    for (int i = 0; i < nin; i++) printf(" %016llx%016llx", (unsigned long long)in[i].q[1], (unsigned long long)in[i].q[0]);
    printf("\n");
  }
}

static u64 get_fpcr(void) { u64 v; __asm__ volatile("mrs %0, fpcr" : "=r"(v)); return v; }
static void set_fpcr(u64 v) { __asm__ volatile("msr fpcr, %0" : : "r"(v) : "memory"); }
/* The FPCR bits a setting really took (AH and FIZ read as zero without FEAT_AFP). */
static u64 get_fpcr_in(u64 want, u64 base) { set_fpcr((base & ~(0xfull << 22 | 3ull)) | want); u64 v = get_fpcr() & (0xfull << 22 | 3ull); set_fpcr(base); return v; }

/* Intel FP reference, "NaN Behavior: FMA (X*Y + Z)": first NaN in X,Y,Z order, quieted. */
static void fma_nan_answers(void) {
  const u32 sn = 0xff812345, qn = 0xffc12345;
  const u64 snd = 0xfff0000000012345ull, qnd = 0xfff8000000012345ull;
  const X128 d = { .q = { 0x0123456789abcdefull, 0xfedcba9876543210ull } };
  for (int n = 0; n < 3; n++) {
    X128 f[4] = { { .f = { 1, 1, 1, 1 } }, { .f = { 2, 2, 2, 2 } }, { .f = { 3, 3, 3, 3 } }, d };
    X128 g[4] = { { .g = { 1, 1 } }, { .g = { 2, 2 } }, { .g = { 3, 3 } }, d };
    f[n] = (X128){ .d = { sn, sn, sn, sn } };
    g[n] = (X128){ .q = { snd, snd } };
    if (n < 2) { f[n + 1].d[1] = 0x7fc54321; g[n + 1].q[1] = 0x7ff8000000054321ull; }
    X128 fps = { .d = { qn, qn, qn, qn } }, fpd = { .q = { qnd, qnd } }, fss = d, fsd = d;
    fss.d[0] = qn;
    fsd.q[0] = qnd;
    for (int m = 0; m < 4; m++) {
      check(0, "fma_ps", h_fma_ps(f[0], f[1], f[2], m & 1, m >> 1), fps, f, 3, m);
      check(1, "fma_ss", h_fma_ss(d, f[0], f[1], f[2], m & 1, m >> 1), fss, f, 4, m);
      check(14, "fma_pd", h_fma_pd(g[0], g[1], g[2], m & 1, m >> 1), fpd, g, 3, m);
      check(15, "fma_sd", h_fma_sd(d, g[0], g[1], g[2], m & 1, m >> 1), fsd, g, 4, m);
    }
  }
}

static void compare_answers(void) {
  /* Predicate truth masks for less, equal, greater, unordered, respectively.
   * Predicates 16..31 repeat the truth values, not the exception behavior. */
  const u8 truth[] = {2, 1, 3, 8, 13, 14, 12, 7, 10, 9, 11, 0, 5, 6, 4, 15};
  const X128 a = { .d = { 0x80000001, 0, 0x7f800000, 0xff812345 } };
  const X128 b = { .d = { 0x80000000, 0x80000000, 0x3f800000, 0x7fc54321 } };
  const X128 in[] = { a, b };
  const X128 min = { .d = { 0x80000001, 0x80000000, 0x3f800000, 0x7fc54321 } };
  const X128 max = { .d = { 0x80000000, 0x80000000, 0x7f800000, 0x7fc54321 } };
  check(10, "vminps", h_vminps(a, b), min, in, 2, 0);
  check(11, "vmaxps", h_vmaxps(a, b), max, in, 2, 0);
  const X128 rev_min = { .d = { 0x80000001, 0, 0x3f800000, 0xff812345 } };
  const X128 rev_max = { .d = { 0x80000000, 0, 0x7f800000, 0xff812345 } };
  check(10, "vminps", h_vminps(b, a), rev_min, in, 2, 1);
  check(11, "vmaxps", h_vmaxps(b, a), rev_max, in, 2, 1);
  for (int p = 0; p < 32; p++) {
    X128 want;
    for (int k = 0; k < 4; k++) want.d[k] = (truth[p & 15] >> k & 1) ? ~0u : 0;
    check(7, "vcmpps", h_vcmpps(a, b, p), want, in, 2, p);
    for (int k = 0; k < 4; k++) {
      X128 aa = a, bb = b, ss = a;
      aa.d[0] = a.d[k]; bb.d[0] = b.d[k]; ss.d[0] = want.d[k];
      check(21, "vcmpss", h_vcmpss(aa, bb, p), ss, (X128[]){ aa, bb }, 2, p);
    }
  }
}

static void conversion_answers(void) {
  const X128 in[] = {
    { .d = { 0x4effffff, 0x4f000000, 0xcf000001, 0x7fc12345 } },
    { .f = { 2.5f, 3.5f, -2.5f, -3.5f } },
    { .d = { 0x7f800000, 0xff800000, 0xcf000000, 1 } },
  };
  const X128 nearest[] = {
    { .d = { 0x7fffff80, 0x80000000, 0x80000000, 0x80000000 } },
    { .sd = { 2, 4, -2, -4 } },
    { .d = { 0x80000000, 0x80000000, 0x80000000, 0 } },
  };
  const X128 trunc[] = { nearest[0], { .sd = { 2, 3, -2, -3 } }, nearest[2] };
  for (int i = 0; i < 3; i++) {
    check(22, "vcvtps2dq", h_vcvtps2dq(in[i]), nearest[i], &in[i], 1, 0);
    check(23, "vcvttps2dq", h_vcvttps2dq(in[i]), trunc[i], &in[i], 1, 0);
    X128 a, b;
    for (int k = 0; k < 4; k++) { a.sd[k] = cvt32(in[i].f[k]); b.sd[k] = cvtt32(in[i].f[k]); }
    check(24, "cvtss2si", a, nearest[i], &in[i], 1, 0);
    check(25, "cvttss2si", b, trunc[i], &in[i], 1, 0);
  }
  const X128 half = { .d = { 0x3f801000, 0xbf801000, 0x33000000, 0x477ff000 } };
  const X128 half_want[] = {
    { .w = { 0x3c00, 0xbc00, 0, 0x7c00 } }, { .w = { 0x3c00, 0xbc01, 0, 0x7bff } },
    { .w = { 0x3c01, 0xbc00, 1, 0x7c00 } }, { .w = { 0x3c00, 0xbc00, 0, 0x7bff } },
  };
  for (int m = 0; m < 8; m++) check(8, "vcvtps2ph", h_vcvtps2ph(half, m), half_want[m & 4 ? 0 : m], &half, 1, m);
  const X128 half_edge = { .d = { 0x33800000, 0xff812345, 0x80000000, 0xff800000 } };
  check(8, "vcvtps2ph", h_vcvtps2ph(half_edge, 0), (X128){ .w = { 1, 0xfe09, 0x8000, 0xfc00 } }, &half_edge, 1, 0);
}

static void unary_answers(void) {
  const X128 a = { .d = { 0x80000000, 0xff812345, 0xbf800000, 0x7f800000 } };
  const X128 b = { .d = { 0x80000001, 0xff812345, 0xbf800000, 0x7f800000 } };
  const X128 sqrt = { .d = { 0x80000000, 0xffc12345, 0xffc00000, 0x7f800000 } };
  const X128 rsqrt = { .d = { 0xff800000, 0xffc12345, 0xffc00000, 0 } };
  const X128 rcp = { .d = { 0xff800000, 0xffc12345, 0x80000000, 0 } };
  check(26, "vsqrtps", h_vsqrtps(a), sqrt, &a, 1, 0);
  check(27, "vrsqrtps", h_vrsqrtps(b), rsqrt, &b, 1, 0);
  const X128 c = { .d = { 0x80000001, 0xff812345, 0xff800000, 0x7f800000 } };
  check(28, "vrcpps", h_vrcpps(c), rcp, &c, 1, 0);
  const X128 dst = { .d = { 0, 1, 0xff812345, 0x12345678 } };
  check(26, "vsqrtps", h_vsqrtss(dst, a), (X128){ .d = { 0x80000000, 1, 0xff812345, 0x12345678 } }, &a, 1, 1);
  check(27, "vrsqrtps", h_vrsqrtss(dst, b), (X128){ .d = { 0xff800000, 1, 0xff812345, 0x12345678 } }, &b, 1, 1);
  check(28, "vrcpps", h_vrcpss(dst, c), (X128){ .d = { 0xff800000, 1, 0xff812345, 0x12345678 } }, &c, 1, 1);
  const X128 rnd = { .f = { -0.5f, 2.5f, -1.5f, 3.5f } };
  const X128 rounded[] = {
    { .f = { -0.0f, 2, -2, 4 } }, { .f = { -1, 2, -2, 3 } },
    { .f = { -0.0f, 3, -1, 4 } }, { .f = { -0.0f, 2, -1, 3 } },
  };
  for (int m = 0; m < 16; m++) {
    X128 want = rounded[m & 4 ? 0 : m & 3], ss = dst;
    ss.d[0] = want.d[0];
    check(29, "vroundps", h_vroundps(rnd, m), want, &rnd, 1, m);
    check(30, "vroundss", h_vroundss(dst, rnd, m), ss, &rnd, 1, m);
  }
}

static void integer_answers(void) {
  const X128 a = { .sd = { INT32_MIN, -32769, -32768, -32767 } };
  const X128 b = { .sd = { 32766, 32767, 32768, INT32_MAX } };
  check(17, "vpackssdw", h_vpackssdw(a, b), (X128){ .sw = { -32768, -32768, -32768, -32767, 32766, 32767, 32767, 32767 } },
        (X128[]){ a, b }, 2, 0);
  const X128 x = { .d = { 0xff812345, 0xff812345, 0xff812345, 0xff812345 } };
  const X128 y = { .d = { 0x7fc54321, 0x7fc54321, 0x7fc54321, 0x7fc54321 } };
  const X128 m = { .d = { 0x80000000, 0x7fffffff, 0xff812345, 0x7fc54321 } };
  check(9, "vblendvps", h_vblendvps(x, y, m), (X128){ .d = { 0x7fc54321, 0xff812345, 0x7fc54321, 0xff812345 } },
        (X128[]){ x, y, m }, 3, 0);
  check(31, "vandnps", h_vandnps(m, (X128){ .d = { ~0u, ~0u, 0x80000000, 0x80000000 } }),
        (X128){ .d = { 0x7fffffff, 0x80000000, 0, 0x80000000 } }, &m, 1, 0);
}

static void random_scalar_answers(void) {
  for (int i = 0; i < 4096; i++) {
    X128 f, si, sti, squares, roots, x, rounded[4];
    for (int k = 0; k < 4; k++) {
      int floor = (int)(next32() % 8192) - 4096, frac = next32() & 3;
      f.f[k] = floor + frac * 0.25f;
      si.sd[k] = floor + (frac > 2 || (frac == 2 && (floor & 1)));
      sti.sd[k] = floor + (floor < 0 && frac != 0);
      const int want[] = { si.sd[k], floor, floor + (frac != 0), sti.sd[k] };
      for (int mode = 0; mode < 4; mode++)
        rounded[mode].f[k] = want[mode] == 0 && floor < 0 ? -0.0f : (float)want[mode];
      u32 root = next32() % 4096;
      roots.f[k] = (float)root;
      squares.f[k] = (float)(root * root);
      x.d[k] = 0x3f800000u + (next32() & 0x03ffffffu); /* Normal result for both estimates. */
    }
    check(22, "vcvtps2dq", h_vcvtps2dq(f), si, &f, 1, 0);
    check(23, "vcvttps2dq", h_vcvttps2dq(f), sti, &f, 1, 0);
    check(26, "vsqrtps", h_vsqrtps(squares), roots, &squares, 1, 0);
    for (int mode = 0; mode < 4; mode++) check(29, "vroundps", h_vroundps(f, mode), rounded[mode], &f, 1, mode);
    X128 rcp = h_vrcpps(x), rsqrt = h_vrsqrtps(x);
    for (int k = 0; k < 4; k++) {
      assert(fabs((double)rcp.f[k] * x.f[k] - 1) <= 1.5 / 4096);
      assert(fabs((double)rsqrt.f[k] * sqrt((double)x.f[k]) - 1) <= 1.5 / 4096);
    }
  }
}

/* Intel FP reference, "NaN Behavior: Add/Sub/Mul/Div": first NaN even if the second signals. */
__attribute__((noinline)) static void arithmetic_nan_answers(X128 a, X128 b, X128 ad, X128 bd) {
  const X128 f = { .d = { 0xffc12345, 0x7fc54321, 0xffc12345, 0x7fc54321 } };
  const X128 d = { .q = { 0xfff8000000012345ull, 0x7ff8000000054321ull } };
  const X128 in[] = { a, b }, ind[] = { ad, bd };
  check(2, "vaddps", h_vaddps(a, b), f, in, 2, 0);
  check(3, "vsubps", h_vsubps(a, b), f, in, 2, 0);
  check(4, "vmulps", h_vmulps(a, b), f, in, 2, 0);
  check(5, "vdivps", h_vdivps(a, b), f, in, 2, 0);
  check(6, "vhaddps", h_vhaddps(a, b), (X128){ .d = { 0xffc12345, 0xffc12345, 0x7fc54321, 0x7fc54321 } }, in, 2, 0);
  check(19, "vaddpd", h_vaddpd(ad, bd), d, ind, 2, 0);
  check(20, "vmulpd", h_vmulpd(ad, bd), d, ind, 2, 0);
}

__attribute__((noinline)) static void float_round(long iters) {
  for (long it = 0; it < iters; it++) {
    X128 a = vec_f(), b = vec_f(), c = (it & 3) == 3 ? cancel_f(a, b) : vec_f(), d = vec_f();
    X128 in[4] = { a, b, c, d };
    for (int m = 0; m < 4; m++) {
      int ng = m & 1, sc = m >> 1;
      check(0, "fma_ps", h_fma_ps(a, b, c, ng, sc), h_fma_ps_scalar(a, b, c, ng, sc), in, 3, m);
      check(1, "fma_ss", h_fma_ss(d, a, b, c, ng, sc), h_fma_ss_scalar(d, a, b, c, ng, sc), in, 4, m);
    }
    check(2, "vaddps", h_vaddps(a, b), h_vaddps_scalar(a, b), in, 2, 0);
    check(3, "vsubps", h_vsubps(a, b), h_vsubps_scalar(a, b), in, 2, 0);
    check(4, "vmulps", h_vmulps(a, b), h_vmulps_scalar(a, b), in, 2, 0);
    check(5, "vdivps", h_vdivps(a, b), h_vdivps_scalar(a, b), in, 2, 0);
    check(6, "vhaddps", h_vhaddps(a, b), h_vhaddps_scalar(a, b), in, 2, 0);
    for (int p = 0; p < 32; p++) check(7, "vcmpps", h_vcmpps(a, b, p), h_vcmpps_scalar(a, b, p), in, 2, p);
    for (int i = 0; i < 8; i++) check(8, "vcvtps2ph", h_vcvtps2ph(a, i), h_vcvtps2ph_scalar(a, i), in, 1, i);
    check(9, "vblendvps", h_vblendvps(a, b, c), h_vblendvps_scalar(a, b, c), in, 3, 0);
    check(10, "vminps", h_vminps(a, b), h_vminps_scalar(a, b), in, 2, 0);
    check(11, "vmaxps", h_vmaxps(a, b), h_vmaxps_scalar(a, b), in, 2, 0);
    X128 ad = vec_d(), bd = vec_d(), cd = (it & 3) == 3 ? cancel_d(ad, bd) : vec_d();
    X128 ind[4] = { ad, bd, cd, d };
    for (int m = 0; m < 4; m++) {
      int ng = m & 1, sc = m >> 1;
      check(14, "fma_pd", h_fma_pd(ad, bd, cd, ng, sc), h_fma_pd_scalar(ad, bd, cd, ng, sc), ind, 3, m);
      check(15, "fma_sd", h_fma_sd(d, ad, bd, cd, ng, sc), h_fma_sd_scalar(d, ad, bd, cd, ng, sc), ind, 4, m);
    }
  }
}

int main(int argc, char **argv) {
  long iters = argc > 1 ? atol(argv[1]) : 200000;
  u64 base = get_fpcr();
#ifdef RT_FPCR_AH
  if (!(get_fpcr_in(2ull, base) & 2ull)) { printf("SKIP: no FEAT_AFP\nPASS: 0 mismatches\n"); return 0; }
  set_fpcr(base | 2ull);
#endif
  fma_nan_answers();
  compare_answers();
  conversion_answers();
  unary_answers();
  integer_answers();
  random_scalar_answers();
  arithmetic_nan_answers((X128){ .d = { 0xffc12345, 0x3f800000, 0xff812345, 0x3f800000 } },
                         (X128){ .d = { 0x7f854321, 0x7fc54321, 0x7fc54321, 0x7f854321 } },
                         (X128){ .q = { 0xfff8000000012345ull, 0x3ff0000000000000ull } },
                         (X128){ .q = { 0x7ff0000000054321ull, 0x7ff0000000054321ull } });
  /* Every edge triple for the FMA forms. */
  for (unsigned i = 0; i < NEF; i++) for (unsigned j = 0; j < NEF; j++) for (unsigned k = 0; k < NEF; k++) {
    X128 a, b, c; for (int l = 0; l < 4; l++) { a.d[l] = edge_f[i]; b.d[l] = edge_f[j]; c.d[l] = edge_f[(k + l) % NEF]; }
    X128 in[3] = { a, b, c };
    for (int m = 0; m < 4; m++) check(0, "fma_ps", h_fma_ps(a, b, c, m & 1, m >> 1), h_fma_ps_scalar(a, b, c, m & 1, m >> 1), in, 3, m);
  }
  for (unsigned i = 0; i < NED; i++) for (unsigned j = 0; j < NED; j++) for (unsigned k = 0; k < NED; k++) {
    X128 a, b, c; for (int l = 0; l < 2; l++) { a.q[l] = edge_d[i]; b.q[l] = edge_d[j]; c.q[l] = edge_d[(k + l) % NED]; }
    X128 in[3] = { a, b, c };
    for (int m = 0; m < 4; m++) check(14, "fma_pd", h_fma_pd(a, b, c, m & 1, m >> 1), h_fma_pd_scalar(a, b, c, m & 1, m >> 1), in, 3, m);
  }
  /* min/max: every ordered pair of edge values, in every lane. */
  for (unsigned i = 0; i < NEF; i++) for (unsigned j = 0; j < NEF; j++) {
    X128 a, b; for (int l = 0; l < 4; l++) { a.d[l] = edge_f[i]; b.d[l] = edge_f[(j + l) % NEF]; }
    X128 in[2] = { a, b };
    check(10, "vminps", h_vminps(a, b), h_vminps_scalar(a, b), in, 2, 0);
    check(11, "vmaxps", h_vmaxps(a, b), h_vmaxps_scalar(a, b), in, 2, 0);
  }
  /* pshufb: every index byte in every position, then random tables and indices. */
  for (int v = 0; v < 256; v++) {
    X128 a = vec_f(), b; for (int k = 0; k < 16; k++) b.b[k] = (u8)(v + 37 * k);
    X128 in[2] = { a, b };
    check(16, "vpshufb", h_vpshufb(a, b), h_vpshufb_scalar(a, b), in, 2, v);
  }
  for (long it = 0; it < iters; it++) {
    X128 a = vec_f(), b, c = vec_f(); for (int k = 0; k < 4; k++) b.d[k] = next32();
    X128 in[2] = { a, b };
    check(16, "vpshufb", h_vpshufb(a, b), h_vpshufb_scalar(a, b), in, 2, 0);
    X128 p, q; for (int k = 0; k < 4; k++) { u32 r = next32(); p.d[k] = (r & 1) ? r : (u32)(s32)(s16)r ^ (r & 0x10000u); q.d[k] = next32() >> (next32() & 31); }
    X128 inp[2] = { p, q };
    check(17, "vpackssdw", h_vpackssdw(p, q), h_vpackssdw_scalar(p, q), inp, 2, 0);
    check(9, "vblendvps", h_vblendvps(a, c, b), h_vblendvps_scalar(a, c, b), in, 2, 0);
    /* vpermd: the whole index dword is random, so the bits above the low 3 must be ignored. */
    Y yi = { vec_f(), b }, yt = { c, vec_f() };
    if (it & 1) for (int k = 0; k < 4; k++) { yi.l.d[k] &= 7; yi.h.d[k] = (yi.h.d[k] & 7) | (next32() & 0xfffffff8u); }
    Y pf = h_vpermd(yi, yt), ps = h_vpermd_scalar(yi, yt);
    X128 iny[4] = { yi.l, yi.h, yt.l, yt.h };
    check(18, "vpermd", pf.l, ps.l, iny, 4, 0);
    check(18, "vpermd", pf.h, ps.h, iny, 4, 1);
  }
  /* The float checks under each FPCR setting: default, the three other rounding modes, FZ, DN, FZ + DN. */
#ifdef RT_FPCR_AH
  /* -DRT_FPCR_AH: the fix-ups rely on FPCR.AH, so only settings with AH apply. Without FEAT_AFP the bit reads as 0. */
  const u64 fpcrs[] = { 2ull, 3ull, 2ull | 1ull << 22, 2ull | 3ull << 22, 2ull | 1ull << 24, 2ull | 1ull << 25 };
#else
  const u64 fpcrs[] = { 0, 1ull << 22, 2ull << 22, 3ull << 22, 1ull << 24, 1ull << 25, 3ull << 24, 1ull << 1, 3ull };
#endif
  for (unsigned f = 0; f < sizeof fpcrs / sizeof fpcrs[0]; f++) {
    long before = fails;
    set_fpcr((base & ~(0xfull << 22 | 3ull)) | fpcrs[f]);
    float_round(f == 0 ? iters : iters / 4);
    set_fpcr(base);
    u64 got = get_fpcr_in(fpcrs[f], base);
    printf("fpcr %#llx (read back %#llx): %ld mismatches\n", (unsigned long long)fpcrs[f], (unsigned long long)got, fails - before);
  }
  for (int i = 0; i < 32; i++) if (names[i]) printf("%-10s %ld cases\n", names[i], counts[i]);
  printf("%s: %ld mismatches\n", fails ? "FAIL" : "PASS", fails);
  return fails != 0;
}
