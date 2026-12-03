#include "rt.h"
#include <assert.h>
#include <signal.h>
#include <sys/mman.h>
#include <unistd.h>

enum { RAX, RCX, RDX, RSP = 4, ALIAS_RAX = 0x1040, ALIAS_RDX = 0x1060, MEMORY = 0x1080 };
enum { DIV_ZERO = 1, DIV_OVERFLOW, INACCESSIBLE };
static const struct Case { u32 entry, fault; u64 hi, lo, d, q, r; } cases[] = {
#include "cases.h"
};
static const struct Case *test;
static unsigned faults;
static Cpu initial;
static u64 *memory;
static size_t page;

static void fault(const RtFault *f) {
    assert(++faults == 1 && test->fault);
    const u64 ip = (u64)IMG + test->entry + 1; // DIV follows push rbx in the guarded bodies.
    assert(f->run->rip == ip);
    Cpu regs = initial;
    regs.r[RSP] -= 8;
    assert(memcmp(regs.r, f->run->r, sizeof regs.r) == 0);
    assert(memcmp(regs.x, f->run->x, sizeof regs.x) == 0);
    u64 resume = ip;
    if (test->fault == INACCESSIBLE) {
        assert(f->signo == SIGBUS || f->signo == SIGSEGV);
        assert(f->addr == (u64)memory);
        assert(mprotect(memory, page, PROT_READ | PROT_WRITE) == 0);
    } else {
        assert(f->signo == SIGFPE && f->code == test->fault && f->addr == ip);
        if (test->entry == ALIAS_RDX) resume += 3; // No RDX can make DIV RDX succeed.
        else if (test->fault == DIV_OVERFLOW) regs.r[RDX] = 0;
        else regs.r[test->entry == ALIAS_RAX ? RAX : RCX] = 3;
    }
    rt_resume(regs.r, regs.x, resume, 0);
}

static void seed(Cpu *c) {
    const u64 sp = c->r[RSP];
    for (unsigned i = 0; i < 16; ++i) {
        c->r[i] = 0x1100 + i;
        c->x[i].q[0] = 0x2200 + i;
        c->x[i].q[1] = 0x3300 + i;
    }
    c->r[RSP] = sp;
    c->r[RAX] = test->lo;
    c->r[RDX] = test->hi;
    c->r[RCX] = test->entry == MEMORY ? (u64)memory : test->d;
    initial = *c;
    rt_dispatch(c, (u64)IMG + test->entry);
    assert(faults == (unsigned)(test->fault != 0));
    assert(c->r[RAX] == test->q && c->r[RDX] == test->r);
    initial.r[RAX] = test->q;
    initial.r[RDX] = test->r;
    initial.r[RSP] += 8;
    if (test->fault == DIV_ZERO && test->entry == 0x1020) initial.r[RCX] = 3;
    assert(memcmp(initial.r, c->r, sizeof c->r) == 0);
    assert(memcmp(initial.x, c->x, sizeof c->x) == 0);
}

int main(void) {
    alarm(10);
    static u8 image[0x3000], seed_image[1];
    static const RtEntry table[] = {{0, seed, 0}};
    static const unsigned n = 1;
    const RtUnit unit = {0, table, &n};
    rt_init(image, sizeof image);
    rt_image_add(seed_image, sizeof seed_image, &unit);
    rt_fault_install(fault);
    page = (size_t)getpagesize();
    memory = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
    assert(memory != MAP_FAILED);
    for (size_t i = 0; i < sizeof cases / sizeof *cases; ++i) {
        test = &cases[i];
        faults = 0;
        *memory = test->d;
        if (test->fault == INACCESSIBLE) assert(mprotect(memory, page, PROT_NONE) == 0);
        fprintf(stderr, "case %zu, entry=%#x hi=%#llx lo=%#llx d=%#llx\n",
                i, test->entry, test->hi, test->lo, test->d);
        rt_call_guest((u64)seed_image, NULL, 0, 0, NULL);
    }
    assert(munmap(memory, page) == 0);
}
