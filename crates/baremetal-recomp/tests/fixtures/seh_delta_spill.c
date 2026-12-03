#include "rt.h"
#include <assert.h>
#include <inttypes.h>
#include <signal.h>
#include <sys/mman.h>
#include <unistd.h>

void f_100(Cpu *c);

enum { RAX, RCX, RDX, RSP = 4, R8 = 8, R10 = 10, R11 };
enum Scenario { FROM_A_FAULT_A, FROM_A_FAULT_B, DIRECT_B, FROM_A_FAULT_BOTH, BACK_EDGE };
static const char *const names[] = {
    [FROM_A_FAULT_A] = "fault-a",
    [FROM_A_FAULT_B] = "fault-b",
    [DIRECT_B] = "direct-b",
    [FROM_A_FAULT_BOTH] = "fault-a-then-b",
    [BACK_EDGE] = "back-edge",
};
enum { STACK_SIZE = 128 * 1024, SEED = 0x80, A = 0x109, B = 0x111, SHARED = 0x119 };
static const u64 load_a = 0x1122334455667788ull, load_b = 0x8877665544332211ull;
static const u64 shared = 0xabcdef1234567890ull;
static const u64 fixed_rax = 0x5555, fixed_r11 = 0x6666, fixed_xmm = 0x7777;
static size_t page;
static enum Scenario scenario;
static int faults;
static Cpu initial, resumed;

static void *page_of(u64 addr) { return (void *)(addr & ~(page - 1)); }
static int expected_faults(void) { return scenario == FROM_A_FAULT_BOTH || scenario == BACK_EDGE ? 2 : 1; }

static void fault(const RtFault *f) {
    const int first = ++faults == 1;
    assert(faults <= expected_faults());
    assert(f->signo == SIGBUS || f->signo == SIGSEGV);
    const int at_a = first && (scenario == FROM_A_FAULT_A || scenario == FROM_A_FAULT_BOTH);
    const int at_shared = first && scenario == BACK_EDGE;
    const unsigned rva = at_a ? A : at_shared ? SHARED : B;
    const u64 sp = initial.r[RSP] - 8;
    fprintf(stderr, "%s: fault #%d at guest RVA %#" PRIx64 " (expected %#x)\n",
            names[scenario], faults, f->run->rip - (u64)IMG, rva);
    assert(f->addr == (at_shared ? initial.r[R8] : sp - (at_a ? 65536 : 32768)));
    assert(f->run->rip == (u64)IMG + rva);
    // The full-spill body can be inlined into f_100; do not require a private host symbol.
    assert(rt_image_of_pc(f->pc) == (u64)IMG);

    Cpu expected = first ? initial : resumed;
    expected.r[RSP] = sp;
    if (scenario == FROM_A_FAULT_B || (scenario == FROM_A_FAULT_BOTH && !first))
        expected.r[RAX] = load_a;
    if (at_shared)
        expected.r[RDX] = load_b;
    if (scenario == BACK_EDGE && !first) {
        expected.r[R10] = shared;
        expected.r[R11]++;
    }
    if (expected.r[RAX] != f->run->r[RAX])
        fprintf(stderr, "rax = %#" PRIx64 ", expected %#" PRIx64 "\n", f->run->r[RAX], expected.r[RAX]);
    assert(memcmp(expected.r, f->run->r, sizeof expected.r) == 0);
    assert(memcmp(expected.x, f->run->x, sizeof expected.x) == 0);

    assert(mprotect(page_of(f->addr), page, PROT_READ | PROT_WRITE) == 0);
    // The first iteration takes B's backedge; the fault there clears CL bit 1 so the next iteration exits.
    if (at_shared)
        assert(mprotect(page_of(sp - 32768), page, PROT_NONE) == 0);
    if (scenario == BACK_EDGE && !first)
        expected.r[RCX] = 0;
    expected.r[RAX] = fixed_rax;
    expected.r[R11] = fixed_r11;
    expected.x[15].q[1] = fixed_xmm;
    resumed = expected;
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
    c->r[RCX] = scenario == BACK_EDGE ? 2 : scenario == DIRECT_B;
    c->r[R8] = scenario == BACK_EDGE ? sp - 98304 : (u64)&shared;
    initial = *c;
    faults = 0;
    *(u64 *)(sp - 65536) = load_a;
    *(u64 *)(sp - 32768) = load_b;
    if (scenario == FROM_A_FAULT_A || scenario == FROM_A_FAULT_BOTH || scenario == DIRECT_B)
        assert(mprotect(page_of(sp - 65536), page, PROT_NONE) == 0);
    if (scenario == FROM_A_FAULT_B || scenario == FROM_A_FAULT_BOTH || scenario == DIRECT_B)
        assert(mprotect(page_of(sp - 32768), page, PROT_NONE) == 0);
    if (scenario == BACK_EDGE) {
        *(u64 *)c->r[R8] = shared;
        assert(mprotect(page_of(c->r[R8]), page, PROT_NONE) == 0);
    }
    f_100(c);

    initial.r[RSP] += 8;
    initial.r[RAX] = scenario == FROM_A_FAULT_A ? load_a : fixed_rax;
    if (scenario == BACK_EDGE)
        initial.r[RCX] = 0;
    initial.r[RDX] = load_b;
    initial.r[R10] = shared;
    initial.r[R11] = fixed_r11 + 1;
    initial.x[15].q[1] = fixed_xmm;
    assert(memcmp(c->r, initial.r, sizeof c->r) == 0);
    assert(memcmp(c->x, initial.x, sizeof c->x) == 0);
    assert(faults == expected_faults());
    if (scenario == DIRECT_B)
        assert(mprotect(page_of(sp - 65536), page, PROT_READ | PROT_WRITE) == 0);
}

int main(int argc, char **argv) {
    assert(argc == 2);
    // Also bound the fixture if the Rust test runner is interrupted.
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
    const int sequence = strcmp(argv[1], "sequence") == 0;
    for (unsigned i = 0; i < sizeof names / sizeof *names; i++) {
        if (!sequence && strcmp(argv[1], names[i]) != 0)
            continue;
        scenario = i;
        fprintf(stderr, "%s: start\n", names[i]);
        rt_call_guest((u64)image + SEED, NULL, 0, 0, NULL);
        fprintf(stderr, "%s: completed\n", names[i]);
        if (!sequence)
            return 0;
    }
    return sequence ? 0 : 2;
}
