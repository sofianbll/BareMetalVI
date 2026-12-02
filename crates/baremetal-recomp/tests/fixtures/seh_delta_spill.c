#include "rt.h"
#include <assert.h>
#include <dlfcn.h>
#include <signal.h>
#include <sys/mman.h>
#include <unistd.h>

void f_100(Cpu *c);

enum { RAX, RCX, RDX, RSP = 4, R8 = 8, R10 = 10, R11 };
enum { FROM_A_FAULT_A, FROM_A_FAULT_B, DIRECT_B };
enum { STACK_SIZE = 128 * 1024, SEED = 0x80, A = 0x109, B = 0x111 };
static const u64 load_a = 0x1122334455667788ull, load_b = 0x8877665544332211ull;
static const u64 shared = 0xabcdef1234567890ull;
static const u64 fixed_rax = 0x5555, fixed_r11 = 0x6666, fixed_xmm = 0x7777;
static size_t page;
static int scenario, faults;
static Cpu initial;

static void *page_of(u64 addr) { return (void *)(addr & ~(page - 1)); }

static void fault(const RtFault *f) {
    assert(++faults == 1);
    assert(f->signo == SIGBUS || f->signo == SIGSEGV);
    const int at_a = scenario == FROM_A_FAULT_A;
    const u64 sp = initial.r[RSP] - 8;
    assert(f->addr == sp - (at_a ? 65536 : 32768));
    assert(f->run->rip == (u64)IMG + (at_a ? A : B));
    assert(rt_image_of_pc(f->pc) == (u64)IMG);
    Dl_info di;
    assert(dladdr((void *)f->pc, &di) && di.dli_sname);
    const char *symbol = di.dli_sname;
    while (*symbol == '_') symbol++;
    assert(strcmp(symbol, "fb_100") == 0);

    Cpu expected = initial;
    expected.r[RSP] = sp;
    if (scenario == FROM_A_FAULT_B) expected.r[RAX] = load_a;
    if (expected.r[RAX] != f->run->r[RAX])
        fprintf(stderr, "fault at %s: rax = %#llx, expected %#llx\n",
                at_a ? "A" : "B", f->run->r[RAX], expected.r[RAX]);
    assert(memcmp(expected.r, f->run->r, sizeof expected.r) == 0);
    assert(memcmp(expected.x, f->run->x, sizeof expected.x) == 0);

    assert(mprotect(page_of(f->addr), page, PROT_READ | PROT_WRITE) == 0);
    expected.r[RAX] = fixed_rax;
    expected.r[R11] = fixed_r11;
    expected.x[15].q[1] = fixed_xmm;
    rt_resume(expected.r, expected.x, f->run->rip, 0);
}

static void seed(Cpu *c) {
    const u64 entry_sp = c->r[RSP], sp = entry_sp - 8;
    for (unsigned i = 0; i < 16; i++) {
        c->r[i] = 0x1000 + i;
        c->x[i].q[0] = 0x2000 + i;
        c->x[i].q[1] = 0x3000 + i;
    }
    c->r[RSP] = entry_sp;
    c->r[RCX] = scenario == DIRECT_B;
    c->r[R8] = (u64)&shared;
    initial = *c;
    *(u64 *)(sp - 65536) = load_a;
    *(u64 *)(sp - 32768) = load_b;
    assert(mprotect(page_of(sp - (scenario == FROM_A_FAULT_A ? 65536 : 32768)), page, PROT_NONE) == 0);
    if (scenario == DIRECT_B)
        assert(mprotect(page_of(sp - 65536), page, PROT_NONE) == 0);
    f_100(c);

    initial.r[RSP] += 8;
    initial.r[RAX] = scenario == FROM_A_FAULT_A ? load_a : fixed_rax;
    initial.r[RDX] = load_b;
    initial.r[R10] = shared;
    initial.r[R11] = fixed_r11 + 1;
    initial.x[15].q[1] = fixed_xmm;
    assert(memcmp(c->r, initial.r, sizeof c->r) == 0);
    assert(memcmp(c->x, initial.x, sizeof c->x) == 0);
    assert(faults == 1);
    if (scenario == DIRECT_B)
        assert(mprotect(page_of(sp - 65536), page, PROT_READ | PROT_WRITE) == 0);
}

int main(int argc, char **argv) {
    assert(argc == 2);
    scenario = atoi(argv[1]);
    // Bound a test whose fault handler cannot return to the lifted frame.
    alarm(10);
    static u8 image[4096], gs[4096];
    static const RtEntry table[] = {{SEED, seed, 0}, {0x100, f_100, 0}};
    static const unsigned n = sizeof table / sizeof *table;
    const RtUnit unit = {&IMG, table, &n};
    page = (size_t)getpagesize();
    assert(page <= 32768 && STACK_SIZE % page == 0);
    u8 *stack = mmap(0, STACK_SIZE, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
    assert(stack != MAP_FAILED);
    rt_thread_init(gs, stack, stack + STACK_SIZE);
    rt_image_add(image, sizeof image, &unit);
    rt_fault_install(fault);
    rt_call_guest((u64)image + SEED, NULL, 0, 0, NULL);
    return 0;
}
