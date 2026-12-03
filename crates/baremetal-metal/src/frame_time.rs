//! Optional native-host wall-time accounting. Legacy counters charge a scope at its end
//! and a GPU buffer at its callback. The interval tracker clips CPU and GPU spans to the
//! same present boundaries and allows two presents for timestamps to arrive.

mod intervals;

use self::intervals::{Totals, Tracker, Window};
use std::collections::HashMap;
use std::fmt;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

static ORIGIN: OnceLock<Instant> = OnceLock::new();
static INTERVALS: Mutex<Tracker<Option<(u64, bool)>>> = Mutex::new(Tracker::new());

fn host_clock() -> u64 {
    host_nanos(objc2_quartz_core::CACurrentMediaTime())
}

fn host_nanos(seconds: f64) -> u64 {
    (seconds * 1e9).round() as u64
}

fn intervals() -> std::sync::MutexGuard<'static, Tracker<Option<(u64, bool)>>> {
    INTERVALS.lock().unwrap_or_else(|e| e.into_inner())
}

#[inline]
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = baremetal_core::switches::TRACE_FRAME_TIME.on()
            || baremetal_core::switches::AB_SCHEDULE.var().is_ok_and(|s| !s.trim().is_empty());
        if on {
            THREAD_TRACE.get_or_init(|| {
                std::env::var("BAREMETAL_TRACE_THREADS").is_ok_and(|v| v == "1")
            });
            TITLE_HOLD_US.get_or_init(|| {
                parse_title_hold_us(std::env::var("BAREMETAL_DEBUG_TITLE_HOLD_US").ok().as_deref())
            });
            let _ = ORIGIN.set(Instant::now());
            intervals().start(host_clock());
        }
        on
    })
}

#[derive(Clone, Copy)]
enum Unit {
    Ms,
    Count,
}

macro_rules! metrics {
    ($($metric:ident => ($name:literal, $unit:ident)),+ $(,)?) => {
        #[derive(Clone, Copy)]
        pub enum Metric { $($metric),+ }
        const FIELDS: &[(&str, Unit)] = &[$(($name, Unit::$unit)),+];
    };
}

metrics! {
    LockHeld => ("lock_held", Ms),
    LockWait => ("lock_wait", Ms),
    LockTakes => ("lock_takes", Count),
    LockMaxHold => ("lock_max_hold", Ms),
    HoldSubmit => ("hold_submit", Ms),
    HoldSync => ("hold_sync", Ms),
    HoldTimer => ("hold_timer", Ms),
    HoldList => ("hold_list", Ms),
    HoldMirror => ("hold_mirror", Ms),
    HoldFence => ("hold_fence", Ms),
    HoldResource => ("hold_resource", Ms),
    HoldOther => ("hold_other", Ms),
    TimerPump => ("timer_pump", Ms),
    TimerFences => ("timer_fences", Ms),
    Submits => ("submits", Count),
    OrderWait => ("order_wait", Ms),
    SyncProbe => ("sync_probe", Ms),
    ProbeReads => ("probe_reads", Count),
    ProbeStale => ("probe_stale", Count),
    SyncPrepare => ("sync_prepare", Ms),
    Pump => ("pump", Ms),
    Pumps => ("pumps", Count),
    Execute => ("execute", Ms),
    Executes => ("executes", Count),
    Prep => ("prep", Ms),
    Cmds => ("cmds", Count),
    Mirror => ("mirror", Ms),
    Mirrors => ("mirrors", Count),
    PoolLast => ("pool_last", Count),
    PoolSearch => ("pool_search", Count),
    BufferFast => ("buffer_fast", Count),
    BufferRetained => ("buffer_retained", Count),
    TableClean => ("table_clean", Count),
    TableScan => ("table_scan", Count),
    TableEntriesSkipped => ("table_entries_skipped", Count),
    MissCold => ("miss_cold", Count),
    MissEvicted => ("miss_evicted", Count),
    MissStale => ("miss_stale", Count),
    MissUncacheable => ("miss_uncacheable", Count),
    MissDisabled => ("miss_disabled", Count),
    MissConstant => ("miss_constant", Count),
    MissTyped => ("miss_typed", Count),
    MissBuffer => ("miss_buffer", Count),
    MissImage => ("miss_image", Count),
    MissSampler => ("miss_sampler", Count),
    MissNull => ("miss_null", Count),
    MissUnknown => ("miss_unknown", Count),
    MissEmpty => ("miss_empty", Count),
    MissForeign => ("miss_foreign", Count),
    MissDeadView => ("miss_dead_view", Count),
    MissUnregistered => ("miss_unregistered", Count),
    MirrorQuick => ("mirror_quick", Count),
    RecordLoads => ("record_loads", Count),
    RegionQueries => ("region_queries", Count),
    CacheWorking => ("cache_working", Count),
    CacheEntriesMax => ("cache_entries_max", Count),
    CacheEvictions => ("cache_evictions", Count),
    MirrorCached => ("mirror_cached", Count),
    MirrorSame => ("mirror_same", Count),
    StampRevalidated => ("stamp_revalidated", Count),
    MirrorBuffer => ("mirror_buffer", Count),
    MirrorTyped => ("mirror_typed", Count),
    MirrorImage => ("mirror_image", Count),
    MirrorSampler => ("mirror_sampler", Count),
    MirrorNull => ("mirror_null", Count),
    ViewMade => ("view_made", Count),
    ViewCached => ("view_cached", Count),
    TexbufMade => ("texbuf_made", Count),
    TexbufCached => ("texbuf_cached", Count),
    EntrySame => ("entry_same", Count),
    SetCommits => ("set_commits", Count),
    SetAdds => ("set_adds", Count),
    SetRemoves => ("set_removes", Count),
    SetCommit => ("set_commit", Ms),
    SafeReads => ("safe_reads", Count),
    SafeRead => ("safe_read", Ms),
    PlainReads => ("plain_reads", Count),
    KernelReads => ("kernel_reads", Count),
    ListFallback => ("list_fallback", Count),
    ListLocal => ("list_local", Count),
    MirrorBatches => ("mirror_batches", Count),
    MirrorsDeferred => ("mirrors_deferred", Count),
    DeviceMirrors => ("device_mirrors", Count),
    DeviceMirror => ("device_mirror", Ms),
    Realize => ("realize", Ms),
    Remirror => ("remirror", Ms),
    Remirrors => ("remirrors", Count),
    RefreshSpans => ("refresh_spans", Ms),
    Twin => ("twin", Ms),
    Backend => ("backend", Ms),
    Follow => ("follow", Ms),
    FollowVisited => ("follow_visited", Count),
    Released => ("released", Ms),
    Resident => ("resident", Ms),
    Build => ("build", Ms),
    Cbs => ("cbs", Count),
    PassesCompute => ("passes_compute", Count),
    PassesRender => ("passes_render", Count),
    PassesBlit => ("passes_blit", Count),
    PassesClear => ("passes_clear", Count),
    Dispatches => ("dispatches", Count),
    Draws => ("draws", Count),
    EncCompute => ("enc_compute", Ms),
    EncRender => ("enc_render", Ms),
    EncBlit => ("enc_blit", Ms),
    EncGate => ("enc_gate", Ms),
    Gates => ("gates", Count),
    Commit => ("commit", Ms),
    HeapSets => ("heap_sets", Ms),
    Gpu => ("gpu", Ms),
    Kernel => ("kernel", Ms),
    CbsDone => ("cbs_done", Count),
    CbLatency => ("cb_latency", Ms),
    CbLatencyMax => ("cb_latency_max", Ms),
    Present => ("present", Ms),
    Drawable => ("drawable", Ms),
    FenceWait => ("fence_wait", Ms),
    FenceWaits => ("fence_waits", Count),
    FencePolls => ("fence_polls", Count),
    TimerSkipped => ("timer_skipped", Count),
    TimerTicks => ("timer_ticks", Count),
    Segments => ("segments", Ms),
    Drain => ("drain", Ms),
    NoteWritten => ("note_written", Ms),
    Typed => ("typed", Ms),
    Args => ("args", Ms),
    MemoryTable => ("memory_table", Ms),
    MemoryTables => ("memory_tables", Count),
    MoreRecords => ("more_records", Ms),
    Texbuf => ("texbuf", Ms),
    FrameCpuLead => ("frame_cpu_lead", Count),
    FrameAdmitted => ("frame_admitted", Count),
    FrameRetired => ("frame_retired", Count),
    FrameAdmissionFull => ("frame_admission_full", Count),
    FrameAdmission => ("frame_admission", Ms),
    FrameInputSamples => ("frame_input_samples", Count),
    FrameInputToPresent => ("input_to_cpu_present", Ms),
    PacketPrep => ("packet_prep", Ms),
    PacketCommands => ("packet_commands", Count),
    // #745 C4.1: Metal's allocated memory at the frame's largest commit, and the CPU copies to
    // and from private render targets (`BAREMETAL_PRIVATE_TARGETS`), which wait for a blit.
    AllocMib => ("alloc_mib", Count),
    PrivateStage => ("private_stage", Ms),
    PrivateStages => ("private_stages", Count),
    // #745 C5.1: compute passes encoded on a second queue (`BAREMETAL_SIDE_QUEUE`).
    SidePasses => ("side_passes", Count),
    // #745 C1.2: render pass boundaries between draws on the same texture levels through
    // different view objects (one pass with `BAREMETAL_MERGE_SAME_TARGETS=1`), and render passes
    // on the targets of the render pass before them with other passes between.
    RpSameSubresource => ("rp_same_subresource", Count),
    RpRepeatTargets => ("rp_repeat_targets", Count),
    // #745: `OMSetRenderTargets` calls bound from the target cache without the title lock
    // (`BAREMETAL_TARGETS_UNLOCKED`), those that took the locked path, and `=verify` mismatches.
    TargetsCached => ("targets_cached", Count),
    TargetsLocked => ("targets_locked", Count),
    TargetsVerifyDiffs => ("targets_verify_diffs", Count),
    TwinLookups => ("twin_lookups", Count),
    TwinMemoHits => ("twin_memo_hits", Count),
    RootsMoved => ("roots_moved", Count),
    QueryResolves => ("query_resolves", Count),
    OcclusionQueries => ("occlusion_queries", Count),
    QueriesBegun => ("queries_begun", Count),
    GateDispatches => ("gate_dispatches", Count),
}

impl Metric {
    fn samples_cpu(self) -> bool {
        matches!(
            self,
            Self::HoldSubmit | Self::HoldSync | Self::HoldTimer | Self::HoldList
                | Self::HoldMirror | Self::HoldResource | Self::HoldFence
                | Self::SyncProbe | Self::SyncPrepare | Self::Execute | Self::Backend
        )
    }
}

const N: usize = FIELDS.len();

struct Counters {
    values: [AtomicU64; N],
    gpu_first: AtomicU64,
    gpu_last: AtomicU64,
}

impl Counters {
    const fn new() -> Self {
        Self {
            values: [const { AtomicU64::new(0) }; N],
            gpu_first: AtomicU64::new(u64::MAX),
            gpu_last: AtomicU64::new(0),
        }
    }

    fn add(&self, metric: Metric, value: u64) {
        self.values[metric as usize].fetch_add(value, Relaxed);
    }

    fn max(&self, metric: Metric, value: u64) {
        self.values[metric as usize].fetch_max(value, Relaxed);
    }

    fn gpu_range(&self, first: u64, last: u64) {
        self.gpu_first.fetch_min(first, Relaxed);
        self.gpu_last.fetch_max(last, Relaxed);
    }

    fn snapshot(&self) -> Snapshot {
        let values = std::array::from_fn(|i| self.values[i].swap(0, Relaxed));
        let first = self.gpu_first.swap(u64::MAX, Relaxed);
        let last = self.gpu_last.swap(0, Relaxed);
        Snapshot {
            values,
            gpu_span: last.saturating_sub(first),
        }
    }
}

static TOTAL: Counters = Counters::new();

struct Snapshot {
    values: [u64; N],
    gpu_span: u64,
}

impl fmt::Display for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for ((name, unit), value) in FIELDS.iter().zip(self.values) {
            match unit {
                Unit::Ms => write!(f, " {name}={:.1}", value as f64 / 1_000_000.0)?,
                Unit::Count => write!(f, " {name}={value}")?,
            }
        }
        write!(f, " gpu_span={:.1}", self.gpu_span as f64 / 1_000_000.0)
    }
}

#[inline]
pub fn count(metric: Metric, n: u64) {
    if enabled() {
        TOTAL.add(metric, n);
        if matches!(metric, Metric::Submits) && thread_trace_enabled() {
            with_thread_counts(|counts| counts.add(ThreadMetric::Submits, n));
        }
    }
}

/// Largest observed value in the current frame interval (diagnostics only).
#[inline]
pub fn maximum(metric: Metric, n: u64) {
    if enabled() { TOTAL.max(metric, n); }
}

#[inline]
pub fn start() -> Option<Instant> {
    enabled().then(Instant::now)
}

fn nanos(time: Duration) -> u64 {
    time.as_nanos().min(u128::from(u64::MAX)) as u64
}

/// A timed host-work scope. Use after acquiring any explicit pacing waits.
pub(crate) struct CpuScope(u64);

impl CpuScope {
    pub(crate) fn new() -> Option<Self> {
        enabled().then(Self::start)
    }

    fn start() -> Self {
        let mut tracker = intervals();
        let start = host_clock();
        tracker.cpu_start(start);
        Self(start)
    }
}

impl Drop for CpuScope {
    fn drop(&mut self) {
        intervals().cpu_end(self.0, host_clock());
    }
}

/// A disabled timer neither reads the clock nor updates counters. Counted scopes record
/// their time and count together on exit, including early returns and errors.
pub struct Timer {
    started: Option<Instant>,
    metric: Metric,
    count: Option<Metric>,
    _cpu: Option<CpuScope>,
}

impl Timer {
    #[inline]
    pub fn new(metric: Metric) -> Self {
        Self::with_count(metric, None)
    }

    #[inline]
    pub fn counted(metric: Metric, count: Metric) -> Self {
        Self::with_count(metric, Some(count))
    }

    #[inline]
    fn with_count(metric: Metric, count: Option<Metric>) -> Self {
        let started = start();
        let cpu = started.filter(|_| metric.samples_cpu()).map(|_| CpuScope::start());
        Self { started, metric, count, _cpu: cpu }
    }

    #[inline]
    pub fn started(&self) -> Option<Instant> {
        self.started
    }
}

impl Drop for Timer {
    #[inline]
    fn drop(&mut self) {
        if let Some(started) = self.started {
            TOTAL.add(self.metric, nanos(started.elapsed()));
            if let Some(count) = self.count {
                TOTAL.add(count, 1);
            }
            if matches!(self.metric, Metric::Present) && thread_trace_enabled() {
                with_thread_counts(|counts| counts.add(ThreadMetric::Presents, 1));
            }
        }
    }
}

pub struct LockTiming {
    held: Instant,
    _cpu: Option<CpuScope>,
}

/// Called just after TITLE.lock(), only when `start()` returned a timestamp.
pub fn lock_acquired(waiting: Instant, kind: Metric) -> LockTiming {
    let held = Instant::now();
    let ns = nanos(held.duration_since(waiting));
    TOTAL.add(Metric::LockWait, ns);
    TOTAL.add(Metric::LockTakes, 1);
    if thread_trace_enabled() {
        with_thread_counts(|counts| {
            counts.add(ThreadMetric::Wait, ns);
            counts.add(ThreadMetric::Takes, 1);
        });
    }
    LockTiming { held, _cpu: kind.samples_cpu().then(CpuScope::start) }
}

/// Called immediately before the TITLE guard unlocks.
pub fn lock_released(timing: LockTiming, kind: Metric) {
    // Test whether the frame rate drops when submissions hold TITLE longer.
    if matches!(kind, Metric::HoldSubmit)
        && let Some(&us) = TITLE_HOLD_US.get()
        && us != 0
    {
        std::thread::sleep(Duration::from_micros(us));
    }
    let ns = nanos(timing.held.elapsed());
    TOTAL.add(Metric::LockHeld, ns);
    TOTAL.add(kind, ns);
    TOTAL.max(Metric::LockMaxHold, ns);
    if thread_trace_enabled() {
        let hold = match kind {
            Metric::HoldSubmit => ThreadMetric::Submit,
            Metric::HoldSync => ThreadMetric::Sync,
            Metric::HoldList => ThreadMetric::List,
            Metric::HoldTimer => ThreadMetric::Timer,
            Metric::HoldFence => ThreadMetric::Fence,
            _ => ThreadMetric::Other,
        };
        with_thread_counts(|counts| {
            counts.add(ThreadMetric::Held, ns);
            counts.add(hold, ns);
        });
    }
}

static THREAD_TRACE: OnceLock<bool> = OnceLock::new();
static TITLE_HOLD_US: OnceLock<u64> = OnceLock::new();

fn parse_title_hold_us(value: Option<&str>) -> u64 {
    value.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0).min(20_000)
}

#[cfg(test)]
thread_local! {
    static TEST_THREAD_TRACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[inline]
fn thread_trace_enabled() -> bool {
    #[cfg(test)]
    if TEST_THREAD_TRACE.get() {
        return true;
    }
    THREAD_TRACE.get().copied().unwrap_or(false)
}

#[derive(Clone, Copy)]
enum ThreadMetric {
    Wait,
    Held,
    Submit,
    Sync,
    List,
    Timer,
    Fence,
    Other,
    Takes,
    Submits,
    Presents,
}

const THREAD_FIELDS: usize = ThreadMetric::Presents as usize + 1;
type ThreadValues = [u64; THREAD_FIELDS];

#[derive(Default)]
struct ThreadCounts([AtomicU64; THREAD_FIELDS]);

impl ThreadCounts {
    fn add(&self, metric: ThreadMetric, value: u64) {
        self.0[metric as usize].fetch_add(value, Relaxed);
    }
}

static THREAD_COUNTS: OnceLock<Mutex<HashMap<u64, Arc<ThreadCounts>>>> = OnceLock::new();

thread_local! {
    static LOCAL_COUNTS: Option<Arc<ThreadCounts>> = current_thread_id().map(|tid| {
        let mut threads = THREAD_COUNTS.get_or_init(Mutex::default)
            .lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(threads.entry(tid).or_default())
    });
}

fn with_thread_counts(update: impl FnOnce(&ThreadCounts)) {
    let _ = LOCAL_COUNTS.try_with(|counts| {
        if let Some(counts) = counts {
            update(counts);
        }
    });
}

fn current_thread_id() -> Option<u64> {
    let mut tid = 0;
    // SAFETY: zero selects the caller; tid is writable.
    (unsafe { libc::pthread_threadid_np(0, &mut tid) } == 0).then_some(tid)
}

#[derive(Default)]
struct ThreadSample {
    name: String,
    cpu: u64,
    counts: ThreadValues,
}

type ThreadSamples = HashMap<u64, ThreadSample>;

unsafe extern "C" {
    fn mach_port_deallocate(task: libc::mach_port_t, name: libc::mach_port_t) -> libc::kern_return_t;
}

struct MachThreads {
    task: libc::mach_port_t,
    ports: libc::thread_act_array_t,
    count: usize,
}

impl MachThreads {
    fn ports(&self) -> &[libc::thread_act_t] {
        if self.count == 0 {
            return &[];
        }
        // SAFETY: task_threads gave us this array of count initialized ports.
        unsafe { std::slice::from_raw_parts(self.ports, self.count) }
    }
}

impl Drop for MachThreads {
    fn drop(&mut self) {
        // SAFETY: each entry owns a send right and the array is a Mach allocation.
        unsafe {
            for &port in self.ports() {
                mach_port_deallocate(self.task, port);
            }
            if self.count != 0 {
                libc::vm_deallocate(self.task, self.ports as _, std::mem::size_of_val(self.ports()));
            }
        }
    }
}

fn sample_threads() -> Option<ThreadSamples> {
    let mut ports = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: this retrieves the current task's port without acquiring a new right.
    #[allow(deprecated)]
    let task = unsafe { libc::mach_task_self() };
    // SAFETY: the two output pointers are writable and the task port is valid.
    if unsafe { libc::task_threads(task, &mut ports, &mut count) } != libc::KERN_SUCCESS {
        return None;
    }
    let threads = MachThreads { task, ports, count: count as usize };
    let mut samples: ThreadSamples =
        threads.ports().iter().filter_map(|&p| sample_thread(p)).collect();
    drop(threads);
    if let Some(registry) = THREAD_COUNTS.get() {
        let mut registry = registry.lock().unwrap_or_else(|e| e.into_inner());
        for (tid, sample) in &mut samples {
            if let Some(counts) = registry.get(tid) {
                sample.counts = counts.0.each_ref().map(|counter| counter.load(Relaxed));
            }
        }
        registry.retain(|_, counts| Arc::strong_count(counts) > 1);
    }
    Some(samples)
}

fn sample_thread(port: libc::thread_act_t) -> Option<(u64, ThreadSample)> {
    let mut id = std::mem::MaybeUninit::<libc::thread_identifier_info>::uninit();
    let mut info = std::mem::MaybeUninit::<libc::thread_extended_info>::zeroed();
    let mut id_count = libc::THREAD_IDENTIFIER_INFO_COUNT;
    let mut info_count = libc::THREAD_EXTENDED_INFO_COUNT;
    // SAFETY: the typed output buffers and counts match the Mach flavors; only read full results.
    let (id, info) = unsafe {
        if libc::thread_info(
            port, libc::THREAD_IDENTIFIER_INFO as _, id.as_mut_ptr().cast(), &mut id_count,
        ) != libc::KERN_SUCCESS
            || id_count != libc::THREAD_IDENTIFIER_INFO_COUNT
            || libc::thread_info(
                port, libc::THREAD_EXTENDED_INFO as _, info.as_mut_ptr().cast(), &mut info_count,
            ) != libc::KERN_SUCCESS
            || info_count != libc::THREAD_EXTENDED_INFO_COUNT
        {
            return None;
        }
        (id.assume_init(), info.assume_init())
    };
    let bytes = info.pth_name.map(|c| c as u8);
    let name = bytes.split(|&byte| byte == 0).next().unwrap_or_default();
    let name = if name.is_empty() {
        "unnamed".into()
    } else {
        String::from_utf8_lossy(name).replace(|c: char| c.is_control() || c == ';', "_")
    };
    let cpu = info.pth_user_time.saturating_add(info.pth_system_time);
    Some((id.thread_id, ThreadSample { name, cpu, ..Default::default() }))
}

fn format_thread_report(elapsed: Duration, before: &ThreadSamples, after: &ThreadSamples) -> String {
    use ThreadMetric::*;

    let mut threads = Vec::with_capacity(after.len());
    for (&tid, sample) in after {
        let previous = before.get(&tid);
        let cpu = sample.cpu.saturating_sub(previous.map_or(0, |p| p.cpu));
        let counts: ThreadValues = std::array::from_fn(|i| {
            sample.counts[i].saturating_sub(previous.map_or(0, |p| p.counts[i]))
        });
        threads.push((tid, &sample.name, cpu, counts));
    }
    threads.sort_unstable_by_key(|(tid, _, cpu, counts)| {
        (std::cmp::Reverse(cpu.saturating_add(counts[Wait as usize])), *tid)
    });
    let secs = elapsed.as_secs_f64();
    let pct = |ns| ns as f64 / (secs * 10_000_000.0);
    let mut line = format!("title threads in the last {secs:.1} s: ");
    for (i, (tid, name, cpu, counts)) in threads.into_iter().take(16).enumerate() {
        if i != 0 {
            line.push_str("; ");
        }
        let value = |m: ThreadMetric| counts[m as usize];
        let _ = write!(
            line,
            "{tid} {name} cpu={:.1}% lock_wait={:.1}% lock_held={:.1}% submit={:.1}% sync={:.1}% list={:.1}% timer={:.1}% takes={} submits={} presents={}",
            pct(cpu), pct(value(Wait)), pct(value(Held)), pct(value(Submit)), pct(value(Sync)),
            pct(value(List)), pct(value(Timer)), value(Takes), value(Submits), value(Presents),
        );
    }
    line
}

fn report_threads() {
    type Sample = (Instant, Option<ThreadSamples>);
    static LAST: Mutex<Option<Sample>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if last.as_ref().is_some_and(|(at, _)| now.duration_since(*at) < Duration::from_secs(1)) {
        return;
    }
    let previous = last.replace((now, sample_threads()));
    // shortcut: completed spans and live threads only, use a timeline for exact boundaries.
    if let (Some((at, Some(previous))), Some((_, Some(current)))) = (previous, last.as_ref()) {
        let line = format_thread_report(now.duration_since(at), &previous, current);
        tracing::info!("{line}");
    }
}

/// `BAREMETAL_TRACE_FRAME_TIME=2`: where the GPU's idle time
/// between command buffers goes, appended to the frame line (#23).
pub fn idle_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        enabled() && baremetal_core::switches::TRACE_FRAME_TIME.var().is_ok_and(|v| v.trim() == "2")
    })
}

/// Command buffers completed this frame: `[commit, GPU start, GPU end]` in host seconds.
static CBS: Mutex<Vec<[f64; 3]>> = Mutex::new(Vec::new());
static IN_FLIGHT: AtomicU64 = AtomicU64::new(0);
static IN_FLIGHT_MAX: AtomicU64 = AtomicU64::new(0);
/// Nanoseconds this frame: queue heads held on a memory value, on a fence, on an action (a
/// present waiting for its drawable, a signal retried); title fence events from
/// SetEventOnCompletion to set; the frame thread's sleep to the next origin tick.
static WAITS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

#[derive(Clone, Copy)]
pub enum Wait {
    HeldValue,
    HeldFence,
    HeldAction,
    Event,
    Origin,
}

pub fn waited(kind: Wait, time: Duration) {
    if idle_enabled() {
        WAITS[kind as usize].fetch_add(nanos(time), Relaxed);
    }
}

/// The host time (`CACurrentMediaTime`, the clock of `GPUStartTime`) of a commit about to happen,
/// 0 with the idle trace off. Counts the command buffer in flight.
pub fn commit_host_time() -> f64 {
    if !idle_enabled() {
        return 0.0;
    }
    let n = IN_FLIGHT.fetch_add(1, Relaxed) + 1;
    IN_FLIGHT_MAX.fetch_max(n, Relaxed);
    objc2_quartz_core::CACurrentMediaTime()
}

/// GPU idle split by cause over command buffers `[commit, start, end]` (seconds), in ms:
/// `(busy, idle_starved, idle_sched, sched_lat)`. A gap before a command buffer committed after
/// the GPU last went idle is starved (the GPU waited for the CPU) up to that commit; the rest of
/// the gap is the GPU's own (event waits, scheduling).
fn idle_split(cbs: &mut [[f64; 3]]) -> [f64; 4] {
    cbs.sort_by(|a, b| a[1].total_cmp(&b[1]));
    let (mut busy, mut starved, mut sched, mut lat) = (0.0, 0.0, 0.0, 0.0);
    let mut end = cbs.first().map_or(0.0, |c| c[1]);
    for &[commit, start, stop] in cbs.iter() {
        if start > end {
            let gap = start - end;
            let s = (commit - end).clamp(0.0, gap);
            starved += s;
            sched += gap - s;
        }
        busy += (stop - start.max(end)).max(0.0);
        end = end.max(stop);
        lat += (start - commit).max(0.0);
    }
    [busy * 1e3, starved * 1e3, sched * 1e3, lat * 1e3]
}

fn idle_report() -> String {
    let mut cbs = std::mem::take(&mut *CBS.lock().unwrap_or_else(|e| e.into_inner()));
    let [busy, starved, sched, lat] = idle_split(&mut cbs);
    let w: Vec<f64> = WAITS.iter().map(|w| w.swap(0, Relaxed) as f64 / 1e6).collect();
    let max = IN_FLIGHT_MAX.swap(IN_FLIGHT.load(Relaxed), Relaxed);
    format!(
        " gpu_busy={busy:.1} idle_starved={starved:.1} idle_sched={sched:.1} sched_lat={lat:.1} in_flight_max={max} held_value={:.1} held_fence={:.1} held_action={:.1} event_wait={:.1} origin_wait={:.1}",
        w[0], w[1], w[2], w[3], w[4]
    )
}

/// Crosses the commit-to-completion boundary of a traced command buffer.
pub(crate) struct GpuSubmission {
    started: Instant,
    submitted: u64,
    /// [`commit_host_time`] (0 with the idle trace off).
    commit: f64,
}

impl GpuSubmission {
    pub(crate) fn begin(started: Instant) -> Self {
        let mut tracker = intervals();
        let submitted = host_clock();
        tracker.gpu_start(submitted);
        Self { started, submitted, commit: commit_host_time() }
    }

    pub(crate) fn execution(&self, first: f64, last: f64) {
        let execution = valid_timestamps(first, last).then(|| Window {
            start: host_nanos(first),
            end: host_nanos(last),
        });
        intervals().gpu_end(self.submitted, host_clock(), execution);
    }
}

fn valid_timestamps(first: f64, last: f64) -> bool {
    first.is_finite() && last.is_finite() && first > 0.0 && last >= first
}

/// Only called by the existing submit-path completion handlers.
pub(crate) fn completed(
    submission: &GpuSubmission,
    gpu_start: f64,
    gpu_end: f64,
    kernel_start: f64,
    kernel_end: f64,
) {
    TOTAL.add(Metric::CbsDone, 1);
    let commit = submission.commit;
    if commit > 0.0 {
        IN_FLIGHT.fetch_sub(1, Relaxed);
        if gpu_start > 0.0 && gpu_end >= gpu_start {
            CBS.lock().unwrap_or_else(|e| e.into_inner()).push([commit, gpu_start, gpu_end]);
        }
    }
    let latency = nanos(submission.started.elapsed());
    TOTAL.add(Metric::CbLatency, latency);
    TOTAL.max(Metric::CbLatencyMax, latency);
    submission.execution(gpu_start, gpu_end);
    if valid_timestamps(gpu_start, gpu_end) {
        TOTAL.add(Metric::Gpu, ((gpu_end - gpu_start) * 1e9) as u64);
        TOTAL.gpu_range((gpu_start * 1e9) as u64, (gpu_end * 1e9) as u64);
    }
    if valid_timestamps(kernel_start, kernel_end) {
        TOTAL.add(Metric::Kernel, ((kernel_end - kernel_start) * 1e9) as u64);
    }
}

/// The A/B settings used since this instant. An untagged report uses the launch settings.
#[derive(Clone, Copy)]
pub struct Phase {
    pub number: u64,
    pub started: Instant,
}

struct FrameLine<'a> {
    phase: Option<Phase>,
    now: Instant,
    wall: Duration,
    snapshot: &'a Snapshot,
    unions: Option<&'a Totals<Option<(u64, bool)>>>,
}

impl fmt::Display for FrameLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "frame time: wall={:.1}", self.wall.as_secs_f64() * 1e3)?;
        if let Some((phase, settled)) = phase_tag(self.phase, self.now, self.wall) {
            write!(f, " ab_phase={phase} ab_settled={}", u8::from(settled))?;
        }
        write!(f, "{}", self.snapshot)?;
        if let Some(totals) = self.unions {
            let ms = |ns: u64| ns as f64 / 1_000_000.0;
            write!(
                f,
                " union_lag={} union_wall={:.1} cpu_union={:.1} gpu_union={:.1} cpu_gpu_overlap={:.1} gpu_union_complete={}",
                intervals::LAG, ms(totals.wall), ms(totals.cpu), ms(totals.gpu),
                ms(totals.overlap), u8::from(totals.gpu_complete),
            )?;
            if let Some((phase, settled)) = totals.tag {
                write!(f, " union_phase={phase} union_settled={}", u8::from(settled))?;
            }
        }
        Ok(())
    }
}

fn phase_tag(phase: Option<Phase>, now: Instant, wall: Duration) -> Option<(u64, bool)> {
    phase.map(|phase| {
        let age = now.duration_since(phase.started);
        let settled = age.saturating_sub(wall) >= Duration::from_secs(5);
        (phase.number, settled)
    })
}

/// One line after the title lock and present timer drop. Report before changing A/B settings.
pub fn report(phase: Option<Phase>) {
    if !enabled() {
        return;
    }
    // Serialize the snapshots and their log lines. Interval writers use a separate mutex.
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let wall = now.duration_since(last.replace(now).unwrap_or(*ORIGIN.get().expect("enabled")));
    let snapshot = TOTAL.snapshot();
    let unions = intervals().present(host_clock(), phase_tag(phase, now, wall));
    let idle = if idle_enabled() { idle_report() } else { String::new() };
    let line = FrameLine { phase, now, wall, snapshot: &snapshot, unions: unions.as_ref() };
    tracing::warn!("{line}{idle}");
    if thread_trace_enabled() {
        report_threads();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_report_ranks_cpu_and_wait_and_keeps_threads_without_lock_takes() {
        use ThreadMetric::*;
        let ms = |value: u64| value * 1_000_000;
        let sample = |name: &str, cpu, metrics: &[(ThreadMetric, u64)]| {
            let mut sample = ThreadSample { name: name.into(), cpu: ms(cpu), ..Default::default() };
            for &(metric, value) in metrics {
                sample.counts[metric as usize] = value;
            }
            sample
        };
        let before = ThreadSamples::from([
            (10, sample("worker", 500, &[])),
            (20, sample("submitter", 100, &[(Wait, ms(100)), (Takes, 4), (Submits, 1)])),
        ]);
        let after = ThreadSamples::from([
            (10, sample("worker", 1150, &[])),
            (20, sample("submitter", 350, &[
                (Wait, ms(600)), (Held, ms(260)), (Submit, ms(120)), (Sync, ms(70)),
                (List, ms(40)), (Timer, ms(20)), (Fence, ms(8)), (Other, ms(2)),
                (Takes, 11), (Submits, 3), (Presents, 1),
            ])),
        ]);
        assert_eq!(
            format_thread_report(Duration::from_secs(2), &before, &after),
            concat!(
                "title threads in the last 2.0 s: ",
                "20 submitter cpu=12.5% lock_wait=25.0% lock_held=13.0% submit=6.0% sync=3.5% list=2.0% timer=1.0% takes=7 submits=2 presents=1; ",
                "10 worker cpu=32.5% lock_wait=0.0% lock_held=0.0% submit=0.0% sync=0.0% list=0.0% timer=0.0% takes=0 submits=0 presents=0",
            ),
        );
    }

    #[test]
    fn mach_finds_the_current_thread_and_accounts_for_its_cpu_time() {
        let tid = current_thread_id().expect("pthread thread id");
        let cpu = || sample_threads().expect("Mach thread list")[&tid].cpu;
        let before = cpu();
        let start = Instant::now();
        let mut value = 1u64;
        while start.elapsed() < Duration::from_millis(50) {
            for _ in 0..256 {
                value = std::hint::black_box(value.rotate_left(7).wrapping_add(1));
            }
        }
        assert!(cpu() > before);
    }

    #[test]
    fn thread_trace_attributes_a_contended_lock_to_the_two_threads() {
        let title = Mutex::new(());
        let current_counts = || {
            sample_threads().expect("Mach thread list")[&current_thread_id().unwrap()].counts
        };
        let (holder, waiter) = std::thread::scope(|scope| {
            TEST_THREAD_TRACE.set(true);
            let start = Instant::now();
            let guard = title.lock().unwrap();
            let timing = lock_acquired(start, Metric::HoldSubmit);
            let (waiting, arrived) = std::sync::mpsc::channel();
            let title = &title;
            let waiter = scope.spawn(move || {
                TEST_THREAD_TRACE.set(true);
                assert!(matches!(title.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
                let start = Instant::now();
                waiting.send(()).unwrap();
                let guard = title.lock().unwrap();
                let timing = lock_acquired(start, Metric::HoldList);
                lock_released(timing, Metric::HoldList);
                drop(guard);
                current_counts()
            });
            arrived.recv().unwrap();
            std::thread::sleep(Duration::from_millis(30));
            lock_released(timing, Metric::HoldSubmit);
            drop(guard);
            TEST_THREAD_TRACE.set(false);
            (current_counts(), waiter.join().unwrap())
        });
        assert!(holder[ThreadMetric::Held as usize] >= 30_000_000);
        assert_eq!(holder[ThreadMetric::Held as usize], holder[ThreadMetric::Submit as usize]);
        assert!(waiter[ThreadMetric::Wait as usize] >= 20_000_000);
        assert_eq!(waiter[ThreadMetric::Takes as usize], 1);
    }

    #[test]
    fn debug_title_hold_is_off_for_missing_or_invalid_values_and_bounded() {
        assert_eq!(parse_title_hold_us(None), 0);
        assert_eq!(parse_title_hold_us(Some("0")), 0);
        assert_eq!(parse_title_hold_us(Some("-1")), 0);
        assert_eq!(parse_title_hold_us(Some("junk")), 0);
        assert_eq!(parse_title_hold_us(Some("125")), 125);
        assert_eq!(parse_title_hold_us(Some("50000")), 20_000);
    }

    #[test]
    fn report_tags_the_completed_phase_and_excludes_intervals_that_overlap_warmup() {
        let started = Instant::now();
        let snapshot = Counters::new().snapshot();
        let line = |number: Option<u64>, elapsed_ms, wall_ms| {
            let phase = number.map(|number| Phase { number, started });
            let now = started + Duration::from_millis(elapsed_ms);
            let wall = Duration::from_millis(wall_ms);
            FrameLine { phase, now, wall, snapshot: &snapshot, unions: None }.to_string()
        };
        assert!(line(None, 0, 16).starts_with("frame time: wall=16.0 lock_held=0.0"));
        assert!(line(Some(1), 5015, 16).starts_with("frame time: wall=16.0 ab_phase=1 ab_settled=0 "));
        assert!(line(Some(1), 5016, 16).starts_with("frame time: wall=16.0 ab_phase=1 ab_settled=1 "));
        assert!(line(Some(2), 16, 16).starts_with("frame time: wall=16.0 ab_phase=2 ab_settled=0 "));
    }

    #[test]
    fn line_labels_delayed_clocks_with_their_own_ab_phase() {
        let now = Instant::now();
        let snapshot = Counters::new().snapshot();
        let unions = Totals {
            tag: Some((1, true)),
            wall: 10_000_000,
            cpu: 8_000_000,
            gpu: 5_000_000,
            overlap: 4_000_000,
            gpu_complete: true,
        };
        let line = FrameLine {
            phase: Some(Phase { number: 2, started: now }),
            now,
            wall: Duration::from_millis(11),
            snapshot: &snapshot,
            unions: Some(&unions),
        }
        .to_string();
        assert!(line.starts_with("frame time: wall=11.0 ab_phase=2 ab_settled=0 "));
        assert!(line.ends_with(
            " union_lag=2 union_wall=10.0 cpu_union=8.0 gpu_union=5.0 cpu_gpu_overlap=4.0 gpu_union_complete=1 union_phase=1 union_settled=1"
        ));
    }

    #[test]
    fn metal_execution_timestamps_use_the_present_clock() {
        use objc2_foundation::NSRange;
        use objc2_metal::*;

        let Some(device) = MTLCreateSystemDefaultDevice() else {
            assert!(!baremetal_core::switches::REQUIRE_GPU.on(), "Metal device required");
            return;
        };
        objc2::rc::autoreleasepool(|_| {
            let queue = device.newCommandQueue().expect("command queue");
            let cb = queue.commandBuffer().expect("command buffer");
            let buf = device
                .newBufferWithLength_options(4096, MTLResourceOptions::StorageModeShared)
                .expect("buffer");
            let blit = cb.blitCommandEncoder().expect("blit encoder");
            blit.fillBuffer_range_value(&buf, NSRange::new(0, 4096), 1);
            blit.endEncoding();

            let submitted = host_clock();
            cb.commit();
            cb.waitUntilCompleted();
            let completed = host_clock();
            let first = cb.GPUStartTime();
            let last = cb.GPUEndTime();
            assert!(cb.error().is_none(), "{:?}", cb.error());
            assert!(valid_timestamps(first, last));
            assert!(submitted <= host_nanos(first));
            assert!(host_nanos(last) <= completed);
        });
    }

    #[test]
    fn add_and_snapshot_reset_totals_maxima_and_gpu_bounds() {
        // Local counters, independent of both the process environment and concurrent users.
        let counters = Counters::new();
        counters.add(Metric::Submits, 1);
        counters.add(Metric::Submits, 2);
        counters.add(Metric::LockHeld, 1_500_000);
        counters.add(Metric::LockHeld, 2_000_000);
        counters.max(Metric::LockMaxHold, 2_000_000);
        counters.max(Metric::LockMaxHold, 1_500_000);
        counters.gpu_range(10_000_000, 12_000_000);
        counters.gpu_range(9_000_000, 11_000_000);
        let snapshot = counters.snapshot();
        assert_eq!(snapshot.values[Metric::Submits as usize], 3);
        assert_eq!(snapshot.values[Metric::LockHeld as usize], 3_500_000);
        assert_eq!(snapshot.values[Metric::LockMaxHold as usize], 2_000_000);
        assert_eq!(snapshot.gpu_span, 3_000_000);
        let line = snapshot.to_string();
        assert!(line.contains(" lock_held=3.5"));
        assert!(line.contains(" submits=3 "));
        assert!(line.ends_with(" gpu_span=3.0"));
        let empty = counters.snapshot();
        assert_eq!(empty.values, [0; N]);
        assert_eq!(empty.gpu_span, 0);
        counters.gpu_range(20_000_000, 21_000_000);
        assert_eq!(counters.snapshot().gpu_span, 1_000_000);
    }

    #[test]
    fn idle_gaps_are_split_into_waiting_for_the_cpu_and_the_gpus_own() {
        // [commit, start, end] in seconds, out of order as completion handlers report them.
        let mut cbs = [
            [0.009, 0.010, 0.012], // committed while the GPU was busy: 1 ms of its own wait
            [0.000, 0.001, 0.005],
            [0.004, 0.005, 0.009], // back to back with the first
            [0.020, 0.021, 0.022], // committed 8 ms after the GPU went idle: 8 starved, 1 own
            [0.020, 0.021, 0.0215], // overlaps the one before (another queue)
        ];
        let [busy, starved, sched, lat] = idle_split(&mut cbs);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(near(busy, 11.0), "{busy}");
        assert!(near(starved, 8.0), "{starved}");
        assert!(near(sched, 2.0), "{sched}");
        assert!(near(lat, 5.0), "{lat}");
        assert_eq!(idle_split(&mut []), [0.0; 4]);
    }

    #[test]
    fn submission_prep_timers_read_no_clock_and_stay_zero_with_tracing_off() {
        if enabled() {
            return; // Run with BAREMETAL_TRACE_FRAME_TIME set: nothing to check.
        }
        use Metric::*;
        let timed = [
            Segments,
            Drain,
            NoteWritten,
            Typed,
            Args,
            MoreRecords,
            Texbuf,
        ];
        for metric in timed {
            assert!(Timer::new(metric).started().is_none());
        }
        let table = Timer::counted(MemoryTable, MemoryTables);
        assert!(table.started().is_none());
        drop(table);
        for metric in timed.into_iter().chain([MemoryTable, MemoryTables]) {
            assert_eq!(TOTAL.values[metric as usize].load(Relaxed), 0);
        }
    }
}
