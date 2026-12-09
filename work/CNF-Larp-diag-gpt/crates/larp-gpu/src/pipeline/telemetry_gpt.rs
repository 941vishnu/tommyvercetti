//! Per-`Pending` wall-clock phase attribution across all PSO producers
//! (background workers and title claimants), opt-in via `LARP_DIAGNOSTICS_GPT=1`
//! in both release and `--features diagnostics` builds.
//!
//! Existing `blobs::in_play_counts()` only aggregates driver calls made inside
//! `blobs::in_play()` (title claimants in `make_here()`), missing background
//! workers (`spawn_worker_slot`) and failed driver creation attempts. This
//! module attaches a bounded lock-free [`MakeRecord`] per [`Pending::make`]
//! generation, captures thread-local phase timings on the active thread
//! (including panics/unwinds and failed cached/uncached driver calls), and
//! exposes point-in-time [`MakeSnapshot`]s for long-wait attribution logs.
//!
//! All durations are explicitly wall-clock (`Instant::elapsed()`), never CPU
//! execution time. When `LARP_DIAGNOSTICS_GPT != 1`, overhead is a single
//! `OnceLock` load with no mutex or heap allocation.

use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

/// Returns `true` when `LARP_DIAGNOSTICS_GPT=1` is set (checked once per process).
pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("LARP_DIAGNOSTICS_GPT")
            .ok()
            .is_some_and(|v| v.trim() == "1")
    })
}

/// Which producer claimed and executed `Pending::make()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MakeOwner {
    Worker(usize),
    TitleClaimant,
}

impl MakeOwner {
    fn pack(self) -> u64 {
        match self {
            Self::TitleClaimant => u64::MAX,
            Self::Worker(slot) => slot as u64,
        }
    }

    fn unpack(raw: u64) -> Self {
        if raw == u64::MAX {
            Self::TitleClaimant
        } else {
            Self::Worker(raw as usize)
        }
    }
}

impl fmt::Display for MakeOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Worker(slot) => write!(f, "worker-{slot}"),
            Self::TitleClaimant => f.write_str("title"),
        }
    }
}

/// Terminal outcome of one `Pending::make()` generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum MakeOutcome {
    InProgress = 0,
    Made = 1,
    Released = 2,
    Passed = 3,
    SkippedBad = 4,
    LeftOut = 5,
    Failed = 6,
    Panicked = 7,
}

impl MakeOutcome {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Made,
            2 => Self::Released,
            3 => Self::Passed,
            4 => Self::SkippedBad,
            5 => Self::LeftOut,
            6 => Self::Failed,
            7 => Self::Panicked,
            _ => Self::InProgress,
        }
    }
}

/// Active wall-clock phase currently executing on the producer thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Phase {
    None = 0,
    Translate = 1,
    BlobIo = 2,
    DriverCached = 3,
    DriverUncached = 4,
    GetBlob = 5,
    BlobPersist = 6,
}

impl Phase {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Translate,
            2 => Self::BlobIo,
            3 => Self::DriverCached,
            4 => Self::DriverUncached,
            5 => Self::GetBlob,
            6 => Self::BlobPersist,
            _ => Self::None,
        }
    }
}

/// Outcome of the on-disk/pending blob lookup inside `blobs::pipeline_in`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum BlobLookup {
    None = 0,
    Hit = 1,
    Absent = 2,
    Damaged = 3,
    Refused = 4,
}

impl BlobLookup {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Hit,
            2 => Self::Absent,
            3 => Self::Damaged,
            4 => Self::Refused,
            _ => Self::None,
        }
    }
}

const HR_NONE: i64 = i64::MIN;

fn unpack_hr(raw: i64) -> Option<i32> {
    if raw == HR_NONE {
        None
    } else {
        Some(raw as i32)
    }
}

/// Per-phase wall-clock counters (microseconds) captured for one `Pending::make()` generation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PhaseCounters {
    pub(crate) translate_make_us: u64,
    pub(crate) translate_wait_us: u64,
    pub(crate) translate_calls: u32,
    pub(crate) blob_io_us: u64,
    pub(crate) blob_reads: u32,
    pub(crate) blob_lookup: BlobLookup,
    pub(crate) blob_bytes: u64,
    pub(crate) driver_cached_ok_us: u64,
    pub(crate) driver_cached_ok_calls: u32,
    pub(crate) driver_cached_err_us: u64,
    pub(crate) driver_cached_err_calls: u32,
    pub(crate) driver_cached_err_hr: Option<i32>,
    pub(crate) driver_uncached_ok_us: u64,
    pub(crate) driver_uncached_ok_calls: u32,
    pub(crate) driver_uncached_err_us: u64,
    pub(crate) driver_uncached_err_calls: u32,
    pub(crate) driver_uncached_err_hr: Option<i32>,
    pub(crate) get_blob_us: u64,
    pub(crate) blob_persist_us: u64,
}

impl Default for BlobLookup {
    fn default() -> Self {
        Self::None
    }
}

/// Point-in-time snapshot of a `Pending`'s latest `make()` generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MakeSnapshot {
    pub(crate) generation: u64,
    pub(crate) total_generations: u64,
    pub(crate) owner: MakeOwner,
    pub(crate) thread_id: u32,
    pub(crate) completed: bool,
    pub(crate) outcome: MakeOutcome,
    /// Final wall-clock duration when `completed == true`; live elapsed
    /// wall-clock duration since make start when `completed == false`.
    pub(crate) wall_us: u64,
    pub(crate) active_phase: Phase,
    pub(crate) active_phase_elapsed_us: u64,
    pub(crate) counters: PhaseCounters,
}

impl MakeSnapshot {
    pub(crate) fn driver_total_us(&self) -> u64 {
        self.counters
            .driver_cached_ok_us
            .saturating_add(self.counters.driver_cached_err_us)
            .saturating_add(self.counters.driver_uncached_ok_us)
            .saturating_add(self.counters.driver_uncached_err_us)
    }

    pub(crate) fn attributed_wall_us(&self) -> u64 {
        self.counters
            .translate_make_us
            .saturating_add(self.counters.translate_wait_us)
            .saturating_add(self.counters.blob_io_us)
            .saturating_add(self.driver_total_us())
            .saturating_add(self.counters.get_blob_us)
            .saturating_add(self.counters.blob_persist_us)
            .saturating_add(self.active_phase_elapsed_us)
    }

    pub(crate) fn other_wall_us(&self) -> u64 {
        self.wall_us.saturating_sub(self.attributed_wall_us())
    }
}

/// Lock-free record for one `Pending::make()` execution.
struct MakeRecord {
    generation: u64,
    owner_packed: u64,
    thread_id: u32,
    started_at: Instant,
    completed: AtomicBool,
    outcome: AtomicU8,
    wall_us: AtomicU64,
    /// Packed `(phase_u8 as u64) << 56 | (started_offset_us & 0x00FF_FFFF_FFFF_FFFF)`.
    active_phase_packed: AtomicU64,
    translate_make_us: AtomicU64,
    translate_wait_us: AtomicU64,
    translate_calls: AtomicU32,
    blob_io_us: AtomicU64,
    blob_reads: AtomicU32,
    blob_lookup: AtomicU8,
    blob_bytes: AtomicU64,
    driver_cached_ok_us: AtomicU64,
    driver_cached_ok_calls: AtomicU32,
    driver_cached_err_us: AtomicU64,
    driver_cached_err_calls: AtomicU32,
    driver_cached_err_hr: AtomicI64,
    driver_uncached_ok_us: AtomicU64,
    driver_uncached_ok_calls: AtomicU32,
    driver_uncached_err_us: AtomicU64,
    driver_uncached_err_calls: AtomicU32,
    driver_uncached_err_hr: AtomicI64,
    get_blob_us: AtomicU64,
    blob_persist_us: AtomicU64,
}

impl MakeRecord {
    fn new(generation: u64, owner: MakeOwner, thread_id: u32, started_at: Instant) -> Self {
        Self {
            generation,
            owner_packed: owner.pack(),
            thread_id,
            started_at,
            completed: AtomicBool::new(false),
            outcome: AtomicU8::new(MakeOutcome::InProgress as u8),
            wall_us: AtomicU64::new(0),
            active_phase_packed: AtomicU64::new(0),
            translate_make_us: AtomicU64::new(0),
            translate_wait_us: AtomicU64::new(0),
            translate_calls: AtomicU32::new(0),
            blob_io_us: AtomicU64::new(0),
            blob_reads: AtomicU32::new(0),
            blob_lookup: AtomicU8::new(BlobLookup::None as u8),
            blob_bytes: AtomicU64::new(0),
            driver_cached_ok_us: AtomicU64::new(0),
            driver_cached_ok_calls: AtomicU32::new(0),
            driver_cached_err_us: AtomicU64::new(0),
            driver_cached_err_calls: AtomicU32::new(0),
            driver_cached_err_hr: AtomicI64::new(HR_NONE),
            driver_uncached_ok_us: AtomicU64::new(0),
            driver_uncached_ok_calls: AtomicU32::new(0),
            driver_uncached_err_us: AtomicU64::new(0),
            driver_uncached_err_calls: AtomicU32::new(0),
            driver_uncached_err_hr: AtomicI64::new(HR_NONE),
            get_blob_us: AtomicU64::new(0),
            blob_persist_us: AtomicU64::new(0),
        }
    }

    fn elapsed_since_start_us(&self) -> u64 {
        u64::try_from(self.started_at.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    fn pack_phase(phase: Phase, offset_us: u64) -> u64 {
        if phase == Phase::None {
            0
        } else {
            ((phase as u64) << 56) | (offset_us & 0x00FF_FFFF_FFFF_FFFF)
        }
    }

    fn unpack_phase(packed: u64) -> (Phase, u64) {
        let phase = Phase::from_u8((packed >> 56) as u8);
        let offset = packed & 0x00FF_FFFF_FFFF_FFFF;
        (phase, offset)
    }

    fn set_active_phase(&self, phase: Phase) -> u64 {
        let offset = self.elapsed_since_start_us();
        self.active_phase_packed
            .store(Self::pack_phase(phase, offset), Ordering::Release);
        offset
    }

    fn clear_active_phase(&self, prev_packed: u64) {
        self.active_phase_packed.store(prev_packed, Ordering::Release);
    }

    fn finish(&self, outcome: MakeOutcome) {
        self.wall_us
            .store(self.elapsed_since_start_us(), Ordering::Release);
        self.active_phase_packed.store(0, Ordering::Release);
        self.outcome.store(outcome as u8, Ordering::Release);
        self.completed.store(true, Ordering::Release);
    }

    fn snapshot(&self, total_generations: u64) -> MakeSnapshot {
        let completed = self.completed.load(Ordering::Acquire);
        let now_us = self.elapsed_since_start_us();
        let wall_us = if completed {
            self.wall_us.load(Ordering::Acquire)
        } else {
            now_us
        };
        let (active_phase, active_phase_elapsed_us) = if completed {
            (Phase::None, 0)
        } else {
            let (p, start_off) = Self::unpack_phase(self.active_phase_packed.load(Ordering::Acquire));
            if p == Phase::None {
                (Phase::None, 0)
            } else {
                (p, now_us.saturating_sub(start_off))
            }
        };
        MakeSnapshot {
            generation: self.generation,
            total_generations,
            owner: MakeOwner::unpack(self.owner_packed),
            thread_id: self.thread_id,
            completed,
            outcome: MakeOutcome::from_u8(self.outcome.load(Ordering::Acquire)),
            wall_us,
            active_phase,
            active_phase_elapsed_us,
            counters: PhaseCounters {
                translate_make_us: self.translate_make_us.load(Ordering::Relaxed),
                translate_wait_us: self.translate_wait_us.load(Ordering::Relaxed),
                translate_calls: self.translate_calls.load(Ordering::Relaxed),
                blob_io_us: self.blob_io_us.load(Ordering::Relaxed),
                blob_reads: self.blob_reads.load(Ordering::Relaxed),
                blob_lookup: BlobLookup::from_u8(self.blob_lookup.load(Ordering::Relaxed)),
                blob_bytes: self.blob_bytes.load(Ordering::Relaxed),
                driver_cached_ok_us: self.driver_cached_ok_us.load(Ordering::Relaxed),
                driver_cached_ok_calls: self.driver_cached_ok_calls.load(Ordering::Relaxed),
                driver_cached_err_us: self.driver_cached_err_us.load(Ordering::Relaxed),
                driver_cached_err_calls: self.driver_cached_err_calls.load(Ordering::Relaxed),
                driver_cached_err_hr: unpack_hr(self.driver_cached_err_hr.load(Ordering::Relaxed)),
                driver_uncached_ok_us: self.driver_uncached_ok_us.load(Ordering::Relaxed),
                driver_uncached_ok_calls: self.driver_uncached_ok_calls.load(Ordering::Relaxed),
                driver_uncached_err_us: self.driver_uncached_err_us.load(Ordering::Relaxed),
                driver_uncached_err_calls: self.driver_uncached_err_calls.load(Ordering::Relaxed),
                driver_uncached_err_hr: unpack_hr(self.driver_uncached_err_hr.load(Ordering::Relaxed)),
                get_blob_us: self.get_blob_us.load(Ordering::Relaxed),
                blob_persist_us: self.blob_persist_us.load(Ordering::Relaxed),
            },
        }
    }
}

/// Per-`Pending` attribution state.
#[derive(Default)]
pub(crate) struct PendingTelemetry {
    generations: AtomicU64,
    latest: Mutex<Option<Arc<MakeRecord>>>,
}

impl PendingTelemetry {
    pub(crate) const fn new() -> Self {
        Self {
            generations: AtomicU64::new(0),
            latest: Mutex::new(None),
        }
    }

    /// Starts a tracked generation only when `LARP_DIAGNOSTICS_GPT=1` is active.
    pub(crate) fn begin_make(&self, owner: MakeOwner) -> Option<MakeScope> {
        if !enabled() {
            return None;
        }
        Some(self.begin_make_inner(owner))
    }

    fn begin_make_inner(&self, owner: MakeOwner) -> MakeScope {
        let generation = self.generations.fetch_add(1, Ordering::Relaxed) + 1;
        let record = Arc::new(MakeRecord::new(generation, owner, current_thread_id(), Instant::now()));
        *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(record.clone());
        let ptr = Arc::as_ptr(&record);
        let prev = ACTIVE_MAKE.with(|cell| {
            let prev = cell.get();
            cell.set(ptr);
            prev
        });
        MakeScope {
            record,
            prev,
            finished: false,
        }
    }

    /// Point-in-time snapshot of the newest make generation (completed or live in-progress).
    pub(crate) fn snapshot(&self) -> Option<MakeSnapshot> {
        let total = self.generations.load(Ordering::Relaxed);
        let guard = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        let rec = guard.as_ref()?.clone();
        drop(guard);
        Some(rec.snapshot(total))
    }
}

thread_local! {
    /// Points to the `Arc<MakeRecord>` currently pinned on this thread's stack by `MakeScope`.
    static ACTIVE_MAKE: Cell<*const MakeRecord> = const { Cell::new(std::ptr::null()) };
}

fn current_thread_id() -> u32 {
    #[cfg(windows)]
    {
        // SAFETY: plain query.
        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// RAII scope pinning the active `MakeRecord` into thread-local storage for the duration of
/// `Pending::make()`, guaranteeing restoration even on unwind/panic.
pub(crate) struct MakeScope {
    record: Arc<MakeRecord>,
    prev: *const MakeRecord,
    finished: bool,
}

impl MakeScope {
    pub(crate) fn finish(mut self, outcome: MakeOutcome) {
        self.record.finish(outcome);
        self.finished = true;
    }
}

impl Drop for MakeScope {
    fn drop(&mut self) {
        if !self.finished {
            let outcome = if std::thread::panicking() {
                MakeOutcome::Panicked
            } else {
                MakeOutcome::Failed
            };
            self.record.finish(outcome);
        }
        ACTIVE_MAKE.with(|cell| cell.set(self.prev));
    }
}

#[inline]
fn with_active(f: impl FnOnce(&MakeRecord)) {
    ACTIVE_MAKE.with(|cell| {
        let ptr = cell.get();
        if !ptr.is_null() {
            // SAFETY: `ptr` points to the `Arc<MakeRecord>` owned by an active `MakeScope` higher
            // up on this exact thread's call stack.
            f(unsafe { &*ptr });
        }
    });
}

/// RAII guard marking an active phase while executing inside a `MakeScope`.
pub(crate) struct PhaseGuard {
    record: *const MakeRecord,
    prev_packed: u64,
    phase: Phase,
    started_at: Instant,
    recorded: bool,
}

impl PhaseGuard {
    /// Records `Translate` phase wall duration split by whether this thread actually ran the
    /// translation (`made_here`) or waited on `OnceLock`.
    pub(crate) fn finish_translate(mut self, made_here: bool) {
        let us = u64::try_from(self.started_at.elapsed().as_micros()).unwrap_or(u64::MAX);
        // SAFETY: `PhaseGuard` does not outlive the active `MakeScope` on this thread.
        let rec = unsafe { &*self.record };
        rec.translate_calls.fetch_add(1, Ordering::Relaxed);
        if made_here {
            rec.translate_make_us.fetch_add(us, Ordering::Relaxed);
        } else {
            rec.translate_wait_us.fetch_add(us, Ordering::Relaxed);
        }
        self.recorded = true;
    }

    pub(crate) fn elapsed_us(&self) -> u64 {
        u64::try_from(self.started_at.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    pub(crate) fn dismiss(mut self) {
        self.recorded = true;
    }
}

impl Drop for PhaseGuard {
    fn drop(&mut self) {
        // SAFETY: `self.record` comes from `ACTIVE_MAKE`, pinned on the same thread by `MakeScope`.
        let rec = unsafe { &*self.record };
        if !self.recorded {
            let us = u64::try_from(self.started_at.elapsed().as_micros()).unwrap_or(u64::MAX);
            match self.phase {
                Phase::Translate => {
                    rec.translate_calls.fetch_add(1, Ordering::Relaxed);
                    rec.translate_wait_us.fetch_add(us, Ordering::Relaxed);
                }
                Phase::BlobIo => {
                    rec.blob_io_us.fetch_add(us, Ordering::Relaxed);
                }
                Phase::DriverCached => {
                    rec.driver_cached_err_calls.fetch_add(1, Ordering::Relaxed);
                    rec.driver_cached_err_us.fetch_add(us, Ordering::Relaxed);
                }
                Phase::DriverUncached => {
                    rec.driver_uncached_err_calls.fetch_add(1, Ordering::Relaxed);
                    rec.driver_uncached_err_us.fetch_add(us, Ordering::Relaxed);
                }
                Phase::GetBlob => {
                    rec.get_blob_us.fetch_add(us, Ordering::Relaxed);
                }
                Phase::BlobPersist => {
                    rec.blob_persist_us.fetch_add(us, Ordering::Relaxed);
                }
                Phase::None => {}
            }
        }
        rec.clear_active_phase(self.prev_packed);
    }
}

/// Enters `phase` on the current active `MakeRecord` (if any).
pub(crate) fn enter_phase(phase: Phase) -> Option<PhaseGuard> {
    let mut out = None;
    with_active(|rec| {
        let prev_packed = rec.active_phase_packed.load(Ordering::Relaxed);
        rec.set_active_phase(phase);
        out = Some(PhaseGuard {
            record: std::ptr::from_ref(rec),
            prev_packed,
            phase,
            started_at: Instant::now(),
            recorded: false,
        });
    });
    out
}

pub(crate) fn record_blob_io(us: u64, lookup: BlobLookup, bytes: u64) {
    with_active(|rec| {
        rec.blob_io_us.fetch_add(us, Ordering::Relaxed);
        rec.blob_reads.fetch_add(1, Ordering::Relaxed);
        rec.blob_lookup.store(lookup as u8, Ordering::Relaxed);
        rec.blob_bytes.fetch_add(bytes, Ordering::Relaxed);
    });
}

pub(crate) fn record_driver_cached(us: u64, err_hr: Option<i32>) {
    with_active(|rec| {
        match err_hr {
            None => {
                rec.driver_cached_ok_calls.fetch_add(1, Ordering::Relaxed);
                rec.driver_cached_ok_us.fetch_add(us, Ordering::Relaxed);
            }
            Some(hr) => {
                rec.driver_cached_err_calls.fetch_add(1, Ordering::Relaxed);
                rec.driver_cached_err_us.fetch_add(us, Ordering::Relaxed);
                rec.driver_cached_err_hr.store(i64::from(hr), Ordering::Relaxed);
                rec.blob_lookup.store(BlobLookup::Refused as u8, Ordering::Relaxed);
            }
        }
    });
}

pub(crate) fn record_driver_uncached(us: u64, err_hr: Option<i32>) {
    with_active(|rec| {
        match err_hr {
            None => {
                rec.driver_uncached_ok_calls.fetch_add(1, Ordering::Relaxed);
                rec.driver_uncached_ok_us.fetch_add(us, Ordering::Relaxed);
            }
            Some(hr) => {
                rec.driver_uncached_err_calls.fetch_add(1, Ordering::Relaxed);
                rec.driver_uncached_err_us.fetch_add(us, Ordering::Relaxed);
                rec.driver_uncached_err_hr.store(i64::from(hr), Ordering::Relaxed);
            }
        }
    });
}

pub(crate) fn record_get_blob(us: u64) {
    with_active(|rec| {
        rec.get_blob_us.fetch_add(us, Ordering::Relaxed);
    });
}

pub(crate) fn record_blob_persist(us: u64) {
    with_active(|rec| {
        rec.blob_persist_us.fetch_add(us, Ordering::Relaxed);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn failed_cached_and_uncached_driver_calls_record_wall_time_and_hr() {
        let tel = PendingTelemetry::new();
        let scope = tel.begin_make_inner(MakeOwner::Worker(3));

        {
            let g = enter_phase(Phase::BlobIo).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
            let us = g.elapsed_us();
            g.dismiss();
            record_blob_io(us, BlobLookup::Hit, 4096);
        }
        {
            let g = enter_phase(Phase::DriverCached).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
            let us = g.elapsed_us();
            g.dismiss();
            record_driver_cached(us, Some(-2147024809i32));
        }
        {
            let g = enter_phase(Phase::DriverUncached).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
            let us = g.elapsed_us();
            g.dismiss();
            record_driver_uncached(us, Some(-2005270523i32));
        }

        scope.finish(MakeOutcome::Failed);

        let snap = tel.snapshot().expect("snapshot present");
        assert!(snap.completed);
        assert_eq!(snap.owner, MakeOwner::Worker(3));
        assert_eq!(snap.outcome, MakeOutcome::Failed);
        assert_eq!(snap.counters.blob_lookup, BlobLookup::Refused);
        assert_eq!(snap.counters.blob_bytes, 4096);
        assert!(snap.counters.blob_io_us > 0);
        assert_eq!(snap.counters.driver_cached_err_calls, 1);
        assert!(snap.counters.driver_cached_err_us > 0);
        assert_eq!(snap.counters.driver_cached_err_hr, Some(-2147024809i32));
        assert_eq!(snap.counters.driver_uncached_err_calls, 1);
        assert!(snap.counters.driver_uncached_err_us > 0);
        assert_eq!(snap.counters.driver_uncached_err_hr, Some(-2005270523i32));
    }

    #[test]
    fn panic_restores_thread_local_scope_and_marks_panicked() {
        let outer = PendingTelemetry::new();
        let inner = PendingTelemetry::new();
        let outer_scope = outer.begin_make_inner(MakeOwner::TitleClaimant);

        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _inner_scope = inner.begin_make_inner(MakeOwner::Worker(1));
            let _phase = enter_phase(Phase::Translate).unwrap();
            panic!("simulated driver panic");
        }));
        assert!(res.is_err());

        let inner_snap = inner.snapshot().expect("inner snapshot");
        assert!(inner_snap.completed);
        assert_eq!(inner_snap.outcome, MakeOutcome::Panicked);
        assert_eq!(inner_snap.active_phase, Phase::None);
        assert_eq!(inner_snap.counters.translate_calls, 1);

        // Outer scope must now be active again on this thread.
        record_get_blob(123);
        outer_scope.finish(MakeOutcome::Made);
        let outer_snap = outer.snapshot().expect("outer snapshot");
        assert_eq!(outer_snap.owner, MakeOwner::TitleClaimant);
        assert_eq!(outer_snap.counters.get_blob_us, 123);
        assert_eq!(ACTIVE_MAKE.with(Cell::get), std::ptr::null());
    }

    #[test]
    fn worker_attribution_visible_to_waiter_in_progress_and_after_completion() {
        let tel = Arc::new(PendingTelemetry::new());
        let entered = Arc::new(Barrier::new(2));
        let proceed = Arc::new(Barrier::new(2));

        let tel_w = tel.clone();
        let entered_w = entered.clone();
        let proceed_w = proceed.clone();
        let worker = std::thread::spawn(move || {
            let scope = tel_w.begin_make_inner(MakeOwner::Worker(5));
            let phase = enter_phase(Phase::DriverUncached).unwrap();
            entered_w.wait();
            proceed_w.wait();
            std::thread::sleep(std::time::Duration::from_millis(3));
            let us = phase.elapsed_us();
            phase.dismiss();
            record_driver_uncached(us, None);
            scope.finish(MakeOutcome::Made);
        });

        entered.wait();
        let live = tel.snapshot().expect("in-progress snapshot");
        assert!(!live.completed);
        assert_eq!(live.owner, MakeOwner::Worker(5));
        assert_eq!(live.outcome, MakeOutcome::InProgress);
        assert_eq!(live.active_phase, Phase::DriverUncached);
        assert_eq!(live.generation, 1);

        proceed.wait();
        worker.join().unwrap();

        let done = tel.snapshot().expect("completed snapshot");
        assert!(done.completed);
        assert_eq!(done.owner, MakeOwner::Worker(5));
        assert_eq!(done.outcome, MakeOutcome::Made);
        assert_eq!(done.active_phase, Phase::None);
        assert_eq!(done.counters.driver_uncached_ok_calls, 1);
        assert!(done.counters.driver_uncached_ok_us > 0);
        assert!(done.wall_us >= done.counters.driver_uncached_ok_us);
    }

    #[test]
    fn repeated_make_generations_isolate_counters() {
        let tel = PendingTelemetry::new();
        {
            let s1 = tel.begin_make_inner(MakeOwner::Worker(0));
            record_blob_io(50, BlobLookup::Hit, 1024);
            s1.finish(MakeOutcome::Released);
        }
        {
            let s2 = tel.begin_make_inner(MakeOwner::TitleClaimant);
            record_driver_cached(75, None);
            s2.finish(MakeOutcome::Made);
        }
        let snap = tel.snapshot().expect("gen 2 snapshot");
        assert_eq!(snap.generation, 2);
        assert_eq!(snap.total_generations, 2);
        assert_eq!(snap.owner, MakeOwner::TitleClaimant);
        assert_eq!(snap.counters.blob_io_us, 0);
        assert_eq!(snap.counters.blob_bytes, 0);
        assert_eq!(snap.counters.driver_cached_ok_us, 75);
    }
}
