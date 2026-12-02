# `BAREMETAL_TRACE_MEMORY`

Logs what the host's memory holds, by kind, every few seconds.

## Default

Unset: off.

## Values

`<seconds>` between samples. `0` or a value that is not a number means 10.

## What it logs

Samples run on the texture-budget path, not on a background timer: a stalled title can delay them. Each sample writes a group of `memory by kind:` lines:

- `textures`: texture copies (count, host MiB as Metal counts them, title MiB) by what they are, by format and by size; how many cover the same title memory (the same range, the same start, any overlap) or hold identical bytes (the same hash of their last upload) (`Title::trace_memory`).
- `buffers`: Metal's whole count; buffers over the title's pools, span buffers and wraps of title pages (no memory of their own); the host's own buffers; released pools held for work in flight; depth textures and twins (`NativeHost::buffer_breakdown`).

On macOS it also writes:

- `pools`: the title's pools, how much of them the title shows the host now (each byte once) and how much of them is in memory now (`mincore`).
- `blank textures`: the texture copies whose last upload was blank.
- `views`: the descriptor view table: entries by kind and free ones; for views of memory, the distinct addresses and the distinct descriptions without the address, and which words of the descriptions take more than one value.
- `shader containers held`: vertex, mesh, pixel (graphics) and compute shader containers still in memory (count, MiB), and how many times a container was read again since the start of the run, from the kept-containers folder, from title memory, or not at all (failed).
- `dense pages`: the pages (and MiB) the dense descriptor heaps have made.
- `shader activity`: title-shader library loads and compute, vertex render and mesh pipeline states obtained since the previous sample, prewarm included in the first. Archive hits count when they return a state. These are counts of activity, not live objects or bytes. `system_wired_mib` is wired memory across macOS at the sample, or `None` if unavailable.
- `process`: the process's footprint and what the compressor or swap holds of it (`TASK_VM_INFO`), malloc's own counters across its zones (`mstats`), the title's C runtime heap (live `malloc`, `_aligned_malloc` and kin blocks of `host_posix/ucrt`, counted only while the trace is on; `baremetal_core::trace_counters::TITLE_CRT_HEAP`), and the 8 VM tags with the most bytes in memory or swapped out (`mach_vm_region_recurse`; tags are `VM_MEMORY_*`: 1-11 malloc, 21 IOKit, which is Metal's, 0 untagged, which is the title's own memory and pools).

The `pools`, `blank textures`, `views` and `shader containers held` lines are in `crates/baremetal-gpu/src/native/textures/memory_trace.rs`; `shader activity`, `dense pages` and `process` in `crates/baremetal-metal/src/memory_trace.rs`.

The same samples add these `observability: memory` markers:

- `gpu heaps`: resource descriptor heaps made for the title (excluding the host's own) and live typed-view entries in the title's heaps. These are counts, not sizes. `dense pages` and `buffers` still give the dense descriptor-page bytes and Metal's device allocation total, respectively.
- `residency`: configured set modes, the observed high-water marks for committed heap-set bytes and allocations named per heap (also in encoder mode), and current committed membership of the pool set (size and count omitted until it exists). Set membership is not a measurement of physically resident bytes; a resource can be named by more than one set.
- `title virtual`: bytes of title address space mapped to known pools. Aliases count once per title address, unlike the physical pool byte counts. This GPU-side sample has no reservation or commit total.
- `caches`: current counts of descriptor mirror snapshots and entries in the four pipeline lookup tables. These are entries, not bytes or unique GPU objects; the trace does not scan disk caches.

On macOS `observability: memory title virtual hle` samples the live reservations in `host_posix::REGIONS` on a separate timer started at the first tracked reservation. `reserved_va_bytes` is the full virtual capacity, including any committed parts. `win32_reserved_va_bytes` and `xmem_reserved_va_bytes` partition it by the API that reserved the range, regardless of which API later commits or frees it. XMem reservations are adopted into this same table, not counted again from XMem's own lookup. This is not all title address space: image and heap allocations outside those APIs are not in the table.

`commit=unavailable`: the table holds reservation extents, not a per-range commit state. On macOS `mem::commit` changes protection; both a reservation and a committed no-access page can have the same protection. `VirtualQuery` and `XMemVirtualQuery` infer commit from protection and cannot settle that distinction. Exact commit accounting would need new range state and updates for overlapping commit, decommit and release, plus the independent physical-page mapping and unmapping paths in `xmem_physical.rs`. The GPU's pool-mapped byte count is not a substitute.

Do not add virtual ranges, pool residency, set membership, device allocation and process footprint: they describe different or overlapping things, not separate shares of unified RAM. For a warm comparison use the same save, console profile, cache seed, residency mode and route.

## Measured

An M3 Pro, 18 GB (Series S, headless, 1 December, world from about 120 s): the title's pools were 7.7 GB, 97% of it shown, so they hold no slack to give back; the title's C runtime heap stayed near 0; the view table grew by about 10,000 entries a second (1.8 million after 4 minutes, 1.33 million of them views of memory with only 66,000 distinct descriptions once the address is left out), which is #668.

New reads per sample: two descriptor-heap list passes, five constant-time cache lengths, one addition per existing pool mapping, cached residency counters and at most two Metal pool-set queries. The existing diagnostics also walk textures, views and mappings, with one `mincore` call and one byte of scratch space per host page for each pool queried in turn; the process VM-tag walk has a 20 ms budget checked between regions. Sample cost, including Metal query latency, has not been measured.

The separate HLE sample sums the allocation table in one pass, without Mach queries. It skips a sample if the table is locked. Off, there is no timer or table walk; reservation registration checks a cached switch.

## Origin

#8 (texture, buffer and shader activity lines); #670 (pools, blank textures, views, process); #683 (shader containers held, dense pages).
