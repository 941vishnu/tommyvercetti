//! Opt-in, bounded per-present CSV telemetry (`LARP_DIAGNOSTICS_GPT=1`, `LARP_DIAG_FRAME_CSV=<abs path>`).
//!
//! Design invariants:
//! - Disabled by default: one `OnceLock` check on the presentation thread when off.
//! - No per-frame filesystem I/O, no DXGI queries, no memory-accounting locks, and no heap
//!   allocations on the presentation thread.
//! - Preallocated bounded `sync_channel` with non-blocking `try_send`; drops increment explicit
//!   loss counters and clear `complete_percentiles_valid` (`0`).
//! - Captures uncapped host present-to-present intervals (including first-frame skip where
//!   `interval_us` is blank and `interval_valid=0`). CSV rows do NOT prove displayed/rendered FPS
//!   or GPU execution time.
//! - `pso_blocked_thread_us_*` is thread-summed microseconds across waiting threads, NOT
//!   wall-clock duration.
//! - Periodic batch + short-timeout flushing bounds tail loss when abrupt process exit bypasses
//!   `Drop`; callers with a clean shutdown path may invoke [`finish`].

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

pub const ENV_ENABLE: &str = "LARP_DIAGNOSTICS_GPT";
pub const ENV_CSV_PATH: &str = "LARP_DIAG_FRAME_CSV";

const DEFAULT_QUEUE_CAPACITY: usize = 4096;
const DEFAULT_FLUSH_BATCH_ROWS: usize = 64;
const DEFAULT_FLUSH_INTERVAL: Duration = Duration::from_millis(250);
const WRITER_BUF_BYTES: usize = 64 * 1024;
const MAX_CONSECUTIVE_WRITE_ERRORS: u32 = 16;

/// Strict RFC 4180 CSV header.
pub const CSV_HEADER: &str = concat!(
    "present_seq,",
    "frame_token,",
    "mono_us,",
    "interval_us,",
    "interval_valid,",
    "pso_blocked_thread_us_total,",
    "pso_blocked_thread_us_delta,",
    "pipelines_making,",
    "texture_mip_drop,",
    "cardmem_soft_pressure,",
    "dropped_records_total,",
    "dropped_since_last,",
    "writer_errors_total,",
    "complete_percentiles_valid,",
    "wide_wait_us_delta,",
    "relay_wait_us_delta,",
    "tex_wait_us_delta,",
    "tex_drain_us_delta,",
    "submit_lock_wait_us_delta\n"
);

/// Cumulative thread-summed microseconds spent blocked on PSO creation/compilation.
///
/// NOTE: Thread-summed across callers, NOT wall-clock duration.
static PSO_BLOCKED_THREAD_US: AtomicU64 = AtomicU64::new(0);
static WIDE_WAIT_US: AtomicU64 = AtomicU64::new(0);
static RELAY_WAIT_US: AtomicU64 = AtomicU64::new(0);
static TEX_WAIT_US: AtomicU64 = AtomicU64::new(0);
static TEX_DRAIN_US: AtomicU64 = AtomicU64::new(0);
static SUBMIT_LOCK_WAIT_US: AtomicU64 = AtomicU64::new(0);

static CAPTURE: OnceLock<Option<Capture>> = OnceLock::new();

/// Adds `us` microseconds of thread-blocked PSO wait time to the cumulative thread-summed counter.
#[inline]
pub fn add_pso_blocked_thread_us(us: u64) {
    if us != 0 {
        PSO_BLOCKED_THREAD_US.fetch_add(us, Ordering::Relaxed);
    }
}

#[inline]
pub fn add_wide_wait_us(us: u64) {
    if us != 0 {
        WIDE_WAIT_US.fetch_add(us, Ordering::Relaxed);
    }
}

#[inline]
pub fn add_relay_wait_us(us: u64) {
    if us != 0 {
        RELAY_WAIT_US.fetch_add(us, Ordering::Relaxed);
    }
}

#[inline]
pub fn add_tex_wait_us(us: u64) {
    if us != 0 {
        TEX_WAIT_US.fetch_add(us, Ordering::Relaxed);
    }
}

#[inline]
pub fn add_tex_drain_us(us: u64) {
    if us != 0 {
        TEX_DRAIN_US.fetch_add(us, Ordering::Relaxed);
    }
}

#[inline]
pub fn add_submit_lock_wait_us(us: u64) {
    if us != 0 {
        SUBMIT_LOCK_WAIT_US.fetch_add(us, Ordering::Relaxed);
    }
}

/// Current cumulative thread-summed PSO blocked microseconds.
#[inline]
pub fn pso_blocked_thread_us_total() -> u64 {
    PSO_BLOCKED_THREAD_US.load(Ordering::Relaxed)
}

/// Records one host presentation event from `Meter::frame`.
///
/// Preserves `Meter::frame`'s uncapped present-to-present interval semantics including
/// `interval_us == None` on the first present.
pub(crate) fn on_present(now: Instant, interval_us: Option<u32>) {
    let Some(capture) = CAPTURE.get_or_init(|| Capture::from_env(now)).as_ref() else {
        return;
    };
    capture.record(PresentInputs {
        now,
        interval_us,
        frame_token: crate::frame::current(),
        pso_blocked_thread_us_total: pso_blocked_thread_us_total(),
        pipelines_making: crate::pipeline::making() as u64,
        texture_mip_drop: crate::cardmem::texture_drop(),
        cardmem_soft_pressure: crate::cardmem::soft_pressure(),
        wide_wait_us_total: WIDE_WAIT_US.load(Ordering::Relaxed),
        relay_wait_us_total: RELAY_WAIT_US.load(Ordering::Relaxed),
        tex_wait_us_total: TEX_WAIT_US.load(Ordering::Relaxed),
        tex_drain_us_total: TEX_DRAIN_US.load(Ordering::Relaxed),
        submit_lock_wait_us_total: SUBMIT_LOCK_WAIT_US.load(Ordering::Relaxed),
    });
}

/// Flushes buffered telemetry records and joins the background writer thread if active.
///
/// Safe to call when telemetry is disabled or multiple times. If the process terminates without
/// calling `finish()`, up to one flush window (`<= 64` rows or `<= 250 ms`) of trailing rows may
/// remain unflushed.
pub fn finish() {
    if let Some(Some(capture)) = CAPTURE.get() {
        capture.finish();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EnvDecision {
    Disabled,
    InvalidPath(&'static str),
    Enabled(PathBuf),
}

fn parse_env(enable: Option<&str>, csv_path: Option<&str>) -> EnvDecision {
    let enabled = enable.is_some_and(|v| v.trim() == "1");
    if !enabled {
        return EnvDecision::Disabled;
    }
    let Some(raw) = csv_path.map(str::trim).filter(|s| !s.is_empty()) else {
        return EnvDecision::InvalidPath("LARP_DIAG_FRAME_CSV is unset or empty");
    };
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return EnvDecision::InvalidPath("LARP_DIAG_FRAME_CSV must be an absolute path");
    }
    EnvDecision::Enabled(path)
}

#[derive(Debug, Clone, Copy)]
struct CaptureConfig {
    queue_capacity: usize,
    flush_batch_rows: usize,
    flush_interval: Duration,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            flush_batch_rows: DEFAULT_FLUSH_BATCH_ROWS,
            flush_interval: DEFAULT_FLUSH_INTERVAL,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PresentInputs {
    now: Instant,
    interval_us: Option<u32>,
    frame_token: u64,
    pso_blocked_thread_us_total: u64,
    pipelines_making: u64,
    texture_mip_drop: u32,
    cardmem_soft_pressure: bool,
    wide_wait_us_total: u64,
    relay_wait_us_total: u64,
    tex_wait_us_total: u64,
    tex_drain_us_total: u64,
    submit_lock_wait_us_total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FrameSample {
    present_seq: u64,
    frame_token: u64,
    mono_us: u64,
    interval_us: Option<u32>,
    pso_blocked_thread_us_total: u64,
    pso_blocked_thread_us_delta: u64,
    pipelines_making: u64,
    texture_mip_drop: u32,
    cardmem_soft_pressure: bool,
    dropped_records_total: u64,
    dropped_since_last: u64,
    writer_errors_total: u64,
    wide_wait_us_delta: u64,
    relay_wait_us_delta: u64,
    tex_wait_us_delta: u64,
    tex_drain_us_delta: u64,
    submit_lock_wait_us_delta: u64,
}

impl FrameSample {
    #[inline]
    fn complete_percentiles_valid(&self) -> bool {
        self.dropped_records_total == 0 && self.writer_errors_total == 0
    }

    fn write_csv_row(&self, out: &mut String) {
        use std::fmt::Write as _;

        out.clear();
        let interval_valid = u8::from(self.interval_us.is_some());
        let pressure = u8::from(self.cardmem_soft_pressure);
        let pct_valid = u8::from(self.complete_percentiles_valid());
        let _ = write!(
            out,
            "{},{},{},",
            self.present_seq, self.frame_token, self.mono_us
        );
        if let Some(us) = self.interval_us {
            let _ = write!(out, "{us}");
        }
        let _ = writeln!(
            out,
            ",{interval_valid},{},{},{},{},{pressure},{},{},{},{pct_valid},{},{},{},{},{}",
            self.pso_blocked_thread_us_total,
            self.pso_blocked_thread_us_delta,
            self.pipelines_making,
            self.texture_mip_drop,
            self.dropped_records_total,
            self.dropped_since_last,
            self.writer_errors_total,
            self.wide_wait_us_delta,
            self.relay_wait_us_delta,
            self.tex_wait_us_delta,
            self.tex_drain_us_delta,
            self.submit_lock_wait_us_delta,
        );
    }
}

enum Msg {
    Sample(FrameSample),
    FlushAndExit,
}

struct Stats {
    dropped_records: AtomicU64,
    dropped_since_last: AtomicU64,
    writer_errors: AtomicU64,
    written_rows: AtomicU64,
    warned_overflow: AtomicBool,
    warned_disconnected: AtomicBool,
    shutdown_requested: AtomicBool,
}

impl Stats {
    fn new() -> Self {
        Self {
            dropped_records: AtomicU64::new(0),
            dropped_since_last: AtomicU64::new(0),
            writer_errors: AtomicU64::new(0),
            written_rows: AtomicU64::new(0),
            warned_overflow: AtomicBool::new(false),
            warned_disconnected: AtomicBool::new(false),
            shutdown_requested: AtomicBool::new(false),
        }
    }

    #[inline]
    fn record_writer_error(&self) {
        self.writer_errors.fetch_add(1, Ordering::Release);
    }
}

struct Capture {
    origin: Instant,
    queue_capacity: usize,
    present_seq: AtomicU64,
    last_pso_blocked_thread_us: AtomicU64,
    last_wide_wait_us: AtomicU64,
    last_relay_wait_us: AtomicU64,
    last_tex_wait_us: AtomicU64,
    last_tex_drain_us: AtomicU64,
    last_submit_lock_wait_us: AtomicU64,
    tx: mpsc::SyncSender<Msg>,
    stats: Arc<Stats>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Capture {
    fn from_env(origin: Instant) -> Option<Self> {
        let enable = std::env::var(ENV_ENABLE).ok();
        let csv_path = std::env::var(ENV_CSV_PATH).ok();
        match parse_env(enable.as_deref(), csv_path.as_deref()) {
            EnvDecision::Disabled => None,
            EnvDecision::InvalidPath(reason) => {
                tracing::warn!(
                    env_enable = ENV_ENABLE,
                    env_csv = ENV_CSV_PATH,
                    reason,
                    "framecapture_gpt: disabled due to invalid configuration"
                );
                None
            }
            EnvDecision::Enabled(path) => Self::spawn_file_with_totals(
                path,
                origin,
                CaptureConfig::default(),
                pso_blocked_thread_us_total(),
                [
                    WIDE_WAIT_US.load(Ordering::Relaxed),
                    RELAY_WAIT_US.load(Ordering::Relaxed),
                    TEX_WAIT_US.load(Ordering::Relaxed),
                    TEX_DRAIN_US.load(Ordering::Relaxed),
                    SUBMIT_LOCK_WAIT_US.load(Ordering::Relaxed),
                ],
            ),
        }
    }

    #[cfg(test)]
    fn spawn_file(
        path: PathBuf,
        origin: Instant,
        config: CaptureConfig,
        initial_pso_blocked_us: u64,
    ) -> Option<Self> {
        Self::spawn_file_with_totals(path, origin, config, initial_pso_blocked_us, [0; 5])
    }

    fn spawn_file_with_totals(
        path: PathBuf,
        origin: Instant,
        config: CaptureConfig,
        initial_pso_blocked_us: u64,
        initial_wait_totals: [u64; 5],
    ) -> Option<Self> {
        let queue_capacity = config.queue_capacity.max(1);
        let flush_batch_rows = config.flush_batch_rows.max(1);
        let flush_interval = config.flush_interval.max(Duration::from_millis(1));
        let normalized = CaptureConfig {
            queue_capacity,
            flush_batch_rows,
            flush_interval,
        };
        let (tx, rx) = mpsc::sync_channel::<Msg>(queue_capacity);
        let stats = Arc::new(Stats::new());
        let worker_stats = Arc::clone(&stats);
        let worker_path = path.clone();
        let handle = match std::thread::Builder::new()
            .name("larp-diag-frame-csv".to_owned())
            .spawn(move || run_file_writer(worker_path, rx, worker_stats, normalized))
        {
            Ok(handle) => handle,
            Err(err) => {
                tracing::warn!(
                    path = %path.display(),
                    %err,
                    "framecapture_gpt: failed to spawn background CSV writer thread; telemetry disabled"
                );
                return None;
            }
        };

        tracing::info!(
            path = %path.display(),
            queue_capacity,
            flush_batch_rows,
            flush_interval_ms = flush_interval.as_millis() as u64,
            "framecapture_gpt: enabled per-present CSV telemetry (host present-to-present uncapped intervals; first frame interval skipped; does not prove displayed/rendered FPS or GPU time; pso_blocked_thread_us is thread-summed not wall-clock duration; drops/errors invalidate complete-frame percentiles; abrupt exit without finish() leaves up to one flush window uncertain)"
        );

        Some(Self {
            origin,
            queue_capacity,
            present_seq: AtomicU64::new(0),
            last_pso_blocked_thread_us: AtomicU64::new(initial_pso_blocked_us),
            last_wide_wait_us: AtomicU64::new(initial_wait_totals[0]),
            last_relay_wait_us: AtomicU64::new(initial_wait_totals[1]),
            last_tex_wait_us: AtomicU64::new(initial_wait_totals[2]),
            last_tex_drain_us: AtomicU64::new(initial_wait_totals[3]),
            last_submit_lock_wait_us: AtomicU64::new(initial_wait_totals[4]),
            tx,
            stats,
            join: Mutex::new(Some(handle)),
        })
    }

    #[cfg(test)]
    fn spawn_with_writer<W: Write + Send + 'static>(
        writer: W,
        origin: Instant,
        config: CaptureConfig,
        initial_pso_blocked_us: u64,
    ) -> Self {
        let queue_capacity = config.queue_capacity.max(1);
        let flush_batch_rows = config.flush_batch_rows.max(1);
        let flush_interval = config.flush_interval.max(Duration::from_millis(1));
        let normalized = CaptureConfig {
            queue_capacity,
            flush_batch_rows,
            flush_interval,
        };
        let (tx, rx) = mpsc::sync_channel::<Msg>(queue_capacity);
        let stats = Arc::new(Stats::new());
        let worker_stats = Arc::clone(&stats);
        let handle = std::thread::Builder::new()
            .name("larp-diag-frame-csv-test".to_owned())
            .spawn(move || run_writer_loop(writer, rx, &worker_stats, normalized, None))
            .expect("spawn test writer thread");
        Self {
            origin,
            queue_capacity,
            present_seq: AtomicU64::new(0),
            last_pso_blocked_thread_us: AtomicU64::new(initial_pso_blocked_us),
            last_wide_wait_us: AtomicU64::new(0),
            last_relay_wait_us: AtomicU64::new(0),
            last_tex_wait_us: AtomicU64::new(0),
            last_tex_drain_us: AtomicU64::new(0),
            last_submit_lock_wait_us: AtomicU64::new(0),
            tx,
            stats,
            join: Mutex::new(Some(handle)),
        }
    }

    fn record(&self, inputs: PresentInputs) -> bool {
        let present_seq = self.present_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let mono_us = inputs
            .now
            .saturating_duration_since(self.origin)
            .as_micros()
            .min(u128::from(u64::MAX)) as u64;
        let prev_pso = self
            .last_pso_blocked_thread_us
            .swap(inputs.pso_blocked_thread_us_total, Ordering::Relaxed);
        let pso_delta = inputs.pso_blocked_thread_us_total.saturating_sub(prev_pso);
        let wide_wait_us_delta = inputs
            .wide_wait_us_total
            .saturating_sub(self.last_wide_wait_us.swap(inputs.wide_wait_us_total, Ordering::Relaxed));
        let relay_wait_us_delta = inputs
            .relay_wait_us_total
            .saturating_sub(self.last_relay_wait_us.swap(inputs.relay_wait_us_total, Ordering::Relaxed));
        let tex_wait_us_delta = inputs
            .tex_wait_us_total
            .saturating_sub(self.last_tex_wait_us.swap(inputs.tex_wait_us_total, Ordering::Relaxed));
        let tex_drain_us_delta = inputs
            .tex_drain_us_total
            .saturating_sub(self.last_tex_drain_us.swap(inputs.tex_drain_us_total, Ordering::Relaxed));
        let submit_lock_wait_us_delta = inputs
            .submit_lock_wait_us_total
            .saturating_sub(self.last_submit_lock_wait_us.swap(inputs.submit_lock_wait_us_total, Ordering::Relaxed));

        let dropped_since_last = self.stats.dropped_since_last.swap(0, Ordering::AcqRel);
        let dropped_records_total = self
            .stats
            .dropped_records
            .load(Ordering::Acquire)
            .max(dropped_since_last);
        let writer_errors_total = self.stats.writer_errors.load(Ordering::Acquire);

        let sample = FrameSample {
            present_seq,
            frame_token: inputs.frame_token,
            mono_us,
            interval_us: inputs.interval_us,
            pso_blocked_thread_us_total: inputs.pso_blocked_thread_us_total,
            pso_blocked_thread_us_delta: pso_delta,
            pipelines_making: inputs.pipelines_making,
            texture_mip_drop: inputs.texture_mip_drop,
            cardmem_soft_pressure: inputs.cardmem_soft_pressure,
            dropped_records_total,
            dropped_since_last,
            writer_errors_total,
            wide_wait_us_delta,
            relay_wait_us_delta,
            tex_wait_us_delta,
            tex_drain_us_delta,
            submit_lock_wait_us_delta,
        };

        match self.tx.try_send(Msg::Sample(sample)) {
            Ok(()) => true,
            Err(mpsc::TrySendError::Full(_)) => {
                self.stats.dropped_records.fetch_add(1, Ordering::Release);
                self.stats
                    .dropped_since_last
                    .fetch_add(dropped_since_last + 1, Ordering::Release);
                if !self.stats.warned_overflow.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        queue_capacity = self.queue_capacity,
                        "framecapture_gpt: bounded telemetry queue overflowed; dropping frame records (complete-frame percentiles are now invalidated)"
                    );
                }
                false
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.stats.dropped_records.fetch_add(1, Ordering::Release);
                self.stats
                    .dropped_since_last
                    .fetch_add(dropped_since_last + 1, Ordering::Release);
                if !self
                    .stats
                    .warned_disconnected
                    .swap(true, Ordering::Relaxed)
                {
                    tracing::warn!(
                        "framecapture_gpt: background CSV writer disconnected; dropping frame records (complete-frame percentiles are now invalidated)"
                    );
                }
                false
            }
        }
    }

    fn finish(&self) {
        self.stats.shutdown_requested.store(true, Ordering::Release);
        let _ = self.tx.try_send(Msg::FlushAndExit);
        if let Some(handle) = self.join.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

fn run_file_writer(
    path: PathBuf,
    rx: mpsc::Receiver<Msg>,
    stats: Arc<Stats>,
    config: CaptureConfig,
) {
    crate::host::background_thread();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(err) = std::fs::create_dir_all(parent) {
                stats.record_writer_error();
                tracing::warn!(
                    path = %path.display(),
                    %err,
                    "framecapture_gpt: failed to create parent directory; stopping writer"
                );
                return;
            }
        }
    }
    let file = match std::fs::File::create(&path) {
        Ok(file) => file,
        Err(err) => {
            stats.record_writer_error();
            tracing::warn!(
                path = %path.display(),
                %err,
                "framecapture_gpt: failed to create CSV file; stopping writer"
            );
            return;
        }
    };
    let writer = BufWriter::with_capacity(WRITER_BUF_BYTES, file);
    run_writer_loop(writer, rx, &stats, config, Some(&path));
}

struct WriterState<'a, W> {
    writer: W,
    line: String,
    stats: &'a Stats,
    path_label: String,
    unflushed_rows: usize,
    last_flush: Instant,
    warned_write_err: bool,
    consecutive_errors: u32,
}

impl<'a, W: Write> WriterState<'a, W> {
    fn new(writer: W, stats: &'a Stats, path: Option<&Path>) -> Self {
        let path_label = path.map_or_else(|| "<in-memory>".to_owned(), |p| p.display().to_string());
        Self {
            writer,
            line: String::with_capacity(256),
            stats,
            path_label,
            unflushed_rows: 0,
            last_flush: Instant::now(),
            warned_write_err: false,
            consecutive_errors: 0,
        }
    }

    fn write_header(&mut self) -> bool {
        if let Err(err) = self
            .writer
            .write_all(CSV_HEADER.as_bytes())
            .and_then(|()| self.writer.flush())
        {
            self.stats.record_writer_error();
            tracing::warn!(
                path = %self.path_label,
                %err,
                "framecapture_gpt: failed to write CSV header; stopping writer"
            );
            return false;
        }
        self.last_flush = Instant::now();
        true
    }

    fn write_sample(&mut self, mut sample: FrameSample) -> bool {
        let errs = self.stats.writer_errors.load(Ordering::Acquire);
        if errs > sample.writer_errors_total {
            sample.writer_errors_total = errs;
        }
        sample.write_csv_row(&mut self.line);
        match self.writer.write_all(self.line.as_bytes()) {
            Ok(()) => {
                self.consecutive_errors = 0;
                self.unflushed_rows += 1;
                self.stats.written_rows.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(err) => {
                self.stats.record_writer_error();
                self.consecutive_errors += 1;
                if !self.warned_write_err {
                    self.warned_write_err = true;
                    tracing::warn!(
                        path = %self.path_label,
                        %err,
                        "framecapture_gpt: CSV write failed (further write errors suppressed)"
                    );
                }
                self.consecutive_errors < MAX_CONSECUTIVE_WRITE_ERRORS
            }
        }
    }

    fn flush(&mut self) -> bool {
        if self.unflushed_rows == 0 {
            self.last_flush = Instant::now();
            return true;
        }
        match self.writer.flush() {
            Ok(()) => {
                self.unflushed_rows = 0;
                self.last_flush = Instant::now();
                self.consecutive_errors = 0;
                true
            }
            Err(err) => {
                self.stats.record_writer_error();
                self.consecutive_errors += 1;
                self.last_flush = Instant::now();
                if !self.warned_write_err {
                    self.warned_write_err = true;
                    tracing::warn!(
                        path = %self.path_label,
                        %err,
                        "framecapture_gpt: CSV flush failed (further write errors suppressed)"
                    );
                }
                self.consecutive_errors < MAX_CONSECUTIVE_WRITE_ERRORS
            }
        }
    }
}

fn run_writer_loop<W: Write>(
    writer: W,
    rx: mpsc::Receiver<Msg>,
    stats: &Stats,
    config: CaptureConfig,
    path: Option<&Path>,
) {
    let mut state = WriterState::new(writer, stats, path);
    if !state.write_header() {
        return;
    }

    let mut clean_shutdown = false;
    loop {
        let wait = config
            .flush_interval
            .saturating_sub(state.last_flush.elapsed())
            .max(Duration::from_millis(1));
        match rx.recv_timeout(wait) {
            Ok(Msg::Sample(sample)) => {
                if !state.write_sample(sample) {
                    let _ = state.flush();
                    break;
                }
                let mut fatal_write_err = false;
                while state.unflushed_rows < config.flush_batch_rows {
                    match rx.try_recv() {
                        Ok(Msg::Sample(next)) => {
                            if !state.write_sample(next) {
                                fatal_write_err = true;
                                break;
                            }
                        }
                        Ok(Msg::FlushAndExit) => {
                            clean_shutdown = true;
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            clean_shutdown = true;
                            break;
                        }
                    }
                }
                if fatal_write_err {
                    let _ = state.flush();
                    break;
                }
                if clean_shutdown {
                    let _ = state.flush();
                    break;
                }
                if state.unflushed_rows >= config.flush_batch_rows
                    || state.last_flush.elapsed() >= config.flush_interval
                {
                    if !state.flush() {
                        break;
                    }
                }
                if stats.shutdown_requested.load(Ordering::Acquire) {
                    while let Ok(msg) = rx.try_recv() {
                        if let Msg::Sample(next) = msg {
                            if !state.write_sample(next) {
                                break;
                            }
                        }
                    }
                    let _ = state.flush();
                    clean_shutdown = true;
                    break;
                }
            }
            Ok(Msg::FlushAndExit) => {
                let _ = state.flush();
                clean_shutdown = true;
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !state.flush() {
                    break;
                }
                if stats.shutdown_requested.load(Ordering::Acquire) {
                    while let Ok(msg) = rx.try_recv() {
                        if let Msg::Sample(next) = msg {
                            if !state.write_sample(next) {
                                break;
                            }
                        }
                    }
                    let _ = state.flush();
                    clean_shutdown = true;
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = state.flush();
                clean_shutdown = true;
                break;
            }
        }
    }

    tracing::info!(
        path = %state.path_label,
        clean_shutdown,
        written_rows = stats.written_rows.load(Ordering::Relaxed),
        dropped_records = stats.dropped_records.load(Ordering::Relaxed),
        writer_errors = stats.writer_errors.load(Ordering::Relaxed),
        "framecapture_gpt: background CSV writer stopped"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    fn sample_inputs(now: Instant, interval_us: Option<u32>, seq_hint: u64) -> PresentInputs {
        PresentInputs {
            now,
            interval_us,
            frame_token: 100 + seq_hint,
            pso_blocked_thread_us_total: seq_hint * 250,
            pipelines_making: seq_hint % 3,
            texture_mip_drop: (seq_hint % 2) as u32,
            cardmem_soft_pressure: seq_hint % 2 == 1,
            wide_wait_us_total: 0,
            relay_wait_us_total: 0,
            tex_wait_us_total: 0,
            tex_drain_us_total: 0,
            submit_lock_wait_us_total: 0,
        }
    }

    #[test]
    fn env_parsing_requires_explicit_opt_in_and_absolute_path() {
        let abs = std::env::temp_dir().join("larp_framecapture_gpt_env_test.csv");
        let abs_str = abs.to_string_lossy().into_owned();

        assert_eq!(parse_env(None, Some(&abs_str)), EnvDecision::Disabled);
        assert_eq!(parse_env(Some("0"), Some(&abs_str)), EnvDecision::Disabled);
        assert_eq!(
            parse_env(Some("true"), Some(&abs_str)),
            EnvDecision::Disabled
        );
        assert_eq!(
            parse_env(Some("1"), None),
            EnvDecision::InvalidPath("LARP_DIAG_FRAME_CSV is unset or empty")
        );
        assert_eq!(
            parse_env(Some("1"), Some("   ")),
            EnvDecision::InvalidPath("LARP_DIAG_FRAME_CSV is unset or empty")
        );
        assert_eq!(
            parse_env(Some("1"), Some("relative/frames.csv")),
            EnvDecision::InvalidPath("LARP_DIAG_FRAME_CSV must be an absolute path")
        );
        assert_eq!(
            parse_env(Some(" 1 "), Some(&format!("  {abs_str}  "))),
            EnvDecision::Enabled(abs)
        );
    }

    #[test]
    fn csv_schema_and_first_frame_skip_formatting() {
        let header_cols = CSV_HEADER.trim_end().split(',').count();
        assert_eq!(header_cols, 19);

        let mut buf = String::new();
        let first = FrameSample {
            present_seq: 1,
            frame_token: 10,
            mono_us: 0,
            interval_us: None,
            pso_blocked_thread_us_total: 0,
            pso_blocked_thread_us_delta: 0,
            pipelines_making: 2,
            texture_mip_drop: 0,
            cardmem_soft_pressure: false,
            dropped_records_total: 0,
            dropped_since_last: 0,
            writer_errors_total: 0,
            wide_wait_us_delta: 0,
            relay_wait_us_delta: 0,
            tex_wait_us_delta: 0,
            tex_drain_us_delta: 0,
            submit_lock_wait_us_delta: 0,
        };
        first.write_csv_row(&mut buf);
        assert_eq!(buf, "1,10,0,,0,0,0,2,0,0,0,0,0,1,0,0,0,0,0\n");
        assert_eq!(buf.trim_end().split(',').count(), header_cols);

        let second = FrameSample {
            present_seq: 2,
            frame_token: 11,
            mono_us: 13_333,
            interval_us: Some(13_333),
            pso_blocked_thread_us_total: 500,
            pso_blocked_thread_us_delta: 500,
            pipelines_making: 1,
            texture_mip_drop: 2,
            cardmem_soft_pressure: true,
            dropped_records_total: 0,
            dropped_since_last: 0,
            writer_errors_total: 0,
            wide_wait_us_delta: 11,
            relay_wait_us_delta: 22,
            tex_wait_us_delta: 33,
            tex_drain_us_delta: 44,
            submit_lock_wait_us_delta: 55,
        };
        second.write_csv_row(&mut buf);
        assert_eq!(buf, "2,11,13333,13333,1,500,500,1,2,1,0,0,0,1,11,22,33,44,55\n");
        assert_eq!(buf.trim_end().split(',').count(), header_cols);

        let dropped = FrameSample {
            dropped_records_total: 3,
            dropped_since_last: 3,
            ..second
        };
        dropped.write_csv_row(&mut buf);
        assert_eq!(buf, "2,11,13333,13333,1,500,500,1,2,1,3,3,0,0,11,22,33,44,55\n");

        let errored = FrameSample {
            writer_errors_total: 1,
            ..second
        };
        errored.write_csv_row(&mut buf);
        assert_eq!(buf, "2,11,13333,13333,1,500,500,1,2,1,0,0,1,0,11,22,33,44,55\n");
    }

    struct GatedWriter {
        output: Arc<Mutex<Vec<u8>>>,
        data_writes: usize,
        entered_row1: Option<mpsc::SyncSender<()>>,
        release_row1: Option<mpsc::Receiver<()>>,
        drained_after_three: Option<mpsc::SyncSender<()>>,
    }

    impl Write for GatedWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let is_header = self.output.lock().unwrap().is_empty();
            if !is_header {
                self.data_writes += 1;
                if self.data_writes == 1 {
                    if let Some(tx) = self.entered_row1.take() {
                        let _ = tx.send(());
                    }
                    if let Some(rx) = self.release_row1.take() {
                        let _ = rx.recv();
                    }
                }
            }
            self.output.lock().unwrap().extend_from_slice(buf);
            if !is_header && self.data_writes == 3 {
                if let Some(tx) = self.drained_after_three.take() {
                    let _ = tx.send(());
                }
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn nonblocking_overflow_tracks_drops_and_invalidates_percentiles() {
        let output = Arc::new(Mutex::new(Vec::new()));
        let (entered_tx, entered_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        let (drained_tx, drained_rx) = mpsc::sync_channel(1);

        let writer = GatedWriter {
            output: Arc::clone(&output),
            data_writes: 0,
            entered_row1: Some(entered_tx),
            release_row1: Some(release_rx),
            drained_after_three: Some(drained_tx),
        };
        let origin = Instant::now();
        let capture = Capture::spawn_with_writer(
            writer,
            origin,
            CaptureConfig {
                queue_capacity: 2,
                flush_batch_rows: 16,
                flush_interval: Duration::from_millis(50),
            },
            0,
        );

        // Frame 1 is picked up by the writer and blocks on the gate.
        assert!(capture.record(sample_inputs(origin, None, 1)));
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("writer should enter row 1 write");

        // Frames 2 and 3 fill the 2-slot bounded queue; 4, 5, 6 must drop without blocking.
        assert!(capture.record(sample_inputs(origin + Duration::from_micros(13_333), Some(13_333), 2)));
        assert!(capture.record(sample_inputs(origin + Duration::from_micros(26_666), Some(13_333), 3)));
        assert!(!capture.record(sample_inputs(origin + Duration::from_micros(40_000), Some(13_334), 4)));
        assert!(!capture.record(sample_inputs(origin + Duration::from_micros(53_333), Some(13_333), 5)));
        assert!(!capture.record(sample_inputs(origin + Duration::from_micros(66_666), Some(13_333), 6)));

        // Release writer, wait for queued frames 1..=3 to drain, then record frame 7.
        release_tx.send(()).expect("release writer gate");
        drained_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("writer should drain frames 1..=3");
        assert!(capture.record(sample_inputs(origin + Duration::from_micros(80_000), Some(13_334), 7)));
        capture.finish();

        assert_eq!(capture.stats.dropped_records.load(Ordering::Acquire), 3);
        assert_eq!(capture.stats.written_rows.load(Ordering::Acquire), 4);

        let csv = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0], CSV_HEADER.trim_end());

        let row1: Vec<&str> = lines[1].split(',').collect();
        assert_eq!(row1[0], "1");
        assert_eq!(row1[3], "");
        assert_eq!(row1[4], "0");
        assert_eq!(row1[10], "0");
        assert_eq!(row1[11], "0");
        assert_eq!(row1[13], "1");

        let row7: Vec<&str> = lines[4].split(',').collect();
        assert_eq!(row7[0], "7");
        assert_eq!(row7[3], "13334");
        assert_eq!(row7[4], "1");
        assert_eq!(row7[10], "3");
        assert_eq!(row7[11], "3");
        assert_eq!(row7[13], "0");
    }

    struct FlushNotifyingWriter {
        pending: Vec<u8>,
        flushed: Arc<Mutex<Vec<u8>>>,
        on_data_flush: mpsc::SyncSender<()>,
    }

    impl Write for FlushNotifyingWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.pending.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            let mut guard = self.flushed.lock().unwrap();
            guard.extend_from_slice(&self.pending);
            self.pending.clear();
            if guard.len() > CSV_HEADER.len() {
                let _ = self.on_data_flush.try_send(());
            }
            Ok(())
        }
    }

    #[test]
    fn periodic_timeout_flushes_without_finish() {
        let flushed = Arc::new(Mutex::new(Vec::new()));
        let (flush_tx, flush_rx) = mpsc::sync_channel(4);
        let writer = FlushNotifyingWriter {
            pending: Vec::new(),
            flushed: Arc::clone(&flushed),
            on_data_flush: flush_tx,
        };
        let origin = Instant::now();
        let capture = Capture::spawn_with_writer(
            writer,
            origin,
            CaptureConfig {
                queue_capacity: 8,
                flush_batch_rows: 64,
                flush_interval: Duration::from_millis(25),
            },
            0,
        );

        assert!(capture.record(sample_inputs(origin, None, 1)));
        flush_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("short timeout should flush buffered row before finish()");

        let snapshot = String::from_utf8(flushed.lock().unwrap().clone()).unwrap();
        assert_eq!(snapshot.lines().count(), 2);

        capture.finish();
    }

    struct FailOnceWriter {
        output: Arc<Mutex<Vec<u8>>>,
        header_done: bool,
        failed_once: bool,
    }

    impl Write for FailOnceWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if !self.header_done {
                self.header_done = true;
                self.output.lock().unwrap().extend_from_slice(buf);
                return Ok(buf.len());
            }
            if !self.failed_once {
                self.failed_once = true;
                return Err(io::Error::new(io::ErrorKind::Other, "simulated write failure"));
            }
            self.output.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn writer_error_invalidates_percentiles_without_panicking() {
        let output = Arc::new(Mutex::new(Vec::new()));
        let writer = FailOnceWriter {
            output: Arc::clone(&output),
            header_done: false,
            failed_once: false,
        };
        let origin = Instant::now();
        let capture = Capture::spawn_with_writer(
            writer,
            origin,
            CaptureConfig {
                queue_capacity: 8,
                flush_batch_rows: 8,
                flush_interval: Duration::from_millis(25),
            },
            0,
        );

        assert!(capture.record(sample_inputs(origin, None, 1)));
        assert!(capture.record(sample_inputs(origin + Duration::from_micros(11_111), Some(11_111), 2)));
        capture.finish();

        assert!(capture.stats.writer_errors.load(Ordering::Acquire) >= 1);
        let csv = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 2);
        let row2: Vec<&str> = lines[1].split(',').collect();
        assert_eq!(row2[0], "2");
        assert_eq!(row2[12], "1");
        assert_eq!(row2[13], "0");
    }

    #[test]
    fn file_writer_creates_csv_and_flushes_cleanly() {
        static UNIQUE: AtomicU64 = AtomicU64::new(0);
        let n = UNIQUE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "larp_framecapture_gpt_test_{}_{}.csv",
            std::process::id(),
            n
        ));
        let origin = Instant::now();
        let capture = Capture::spawn_file(
            path.clone(),
            origin,
            CaptureConfig {
                queue_capacity: 8,
                flush_batch_rows: 2,
                flush_interval: Duration::from_millis(50),
            },
            100,
        )
        .expect("spawn file capture");

        assert!(capture.record(PresentInputs {
            now: origin,
            interval_us: None,
            frame_token: 1,
            pso_blocked_thread_us_total: 100,
            pipelines_making: 0,
            texture_mip_drop: 0,
            cardmem_soft_pressure: false,
            wide_wait_us_total: 0,
            relay_wait_us_total: 0,
            tex_wait_us_total: 0,
            tex_drain_us_total: 0,
            submit_lock_wait_us_total: 0,
        }));
        assert!(capture.record(PresentInputs {
            now: origin + Duration::from_micros(13_333),
            interval_us: Some(13_333),
            frame_token: 2,
            pso_blocked_thread_us_total: 450,
            pipelines_making: 2,
            texture_mip_drop: 1,
            cardmem_soft_pressure: true,
            wide_wait_us_total: 10,
            relay_wait_us_total: 20,
            tex_wait_us_total: 30,
            tex_drain_us_total: 40,
            submit_lock_wait_us_total: 50,
        }));
        assert!(capture.record(PresentInputs {
            now: origin + Duration::from_micros(24_444),
            interval_us: Some(11_111),
            frame_token: 3,
            pso_blocked_thread_us_total: 450,
            pipelines_making: 0,
            texture_mip_drop: 1,
            cardmem_soft_pressure: false,
            wide_wait_us_total: 10,
            relay_wait_us_total: 20,
            tex_wait_us_total: 30,
            tex_drain_us_total: 40,
            submit_lock_wait_us_total: 50,
        }));
        capture.finish();

        let contents = std::fs::read_to_string(&path).expect("read generated CSV");
        let _ = std::fs::remove_file(&path);
        let lines: Vec<&str> = contents.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], CSV_HEADER.trim_end());
        assert_eq!(lines[1], "1,1,0,,0,100,0,0,0,0,0,0,0,1,0,0,0,0,0");
        assert_eq!(lines[2], "2,2,13333,13333,1,450,350,2,1,1,0,0,0,1,10,20,30,40,50");
        assert_eq!(lines[3], "3,3,24444,11111,1,450,0,0,1,0,0,0,0,1,0,0,0,0,0");
    }

    #[test]
    fn wait_deltas_attribute_per_present_intervals() {
        let output = Arc::new(Mutex::new(Vec::new()));
        let origin = Instant::now();
        let capture = Capture::spawn_with_writer(
            GatedWriter {
                output: Arc::clone(&output),
                data_writes: 0,
                entered_row1: None,
                release_row1: None,
                drained_after_three: None,
            },
            origin,
            CaptureConfig {
                queue_capacity: 8,
                flush_batch_rows: 4,
                flush_interval: Duration::from_millis(20),
            },
            0,
        );
        assert!(capture.record(PresentInputs {
            now: origin,
            interval_us: None,
            frame_token: 1,
            pso_blocked_thread_us_total: 0,
            pipelines_making: 0,
            texture_mip_drop: 0,
            cardmem_soft_pressure: false,
            wide_wait_us_total: 100,
            relay_wait_us_total: 200,
            tex_wait_us_total: 300,
            tex_drain_us_total: 400,
            submit_lock_wait_us_total: 500,
        }));
        assert!(capture.record(PresentInputs {
            now: origin + Duration::from_micros(15_000),
            interval_us: Some(15_000),
            frame_token: 2,
            pso_blocked_thread_us_total: 0,
            pipelines_making: 0,
            texture_mip_drop: 0,
            cardmem_soft_pressure: false,
            wide_wait_us_total: 125,
            relay_wait_us_total: 250,
            tex_wait_us_total: 300,
            tex_drain_us_total: 475,
            submit_lock_wait_us_total: 510,
        }));
        assert!(capture.record(PresentInputs {
            now: origin + Duration::from_micros(25_000),
            interval_us: Some(10_000),
            frame_token: 3,
            pso_blocked_thread_us_total: 0,
            pipelines_making: 0,
            texture_mip_drop: 0,
            cardmem_soft_pressure: false,
            wide_wait_us_total: 125,
            relay_wait_us_total: 250,
            tex_wait_us_total: 300,
            tex_drain_us_total: 475,
            submit_lock_wait_us_total: 510,
        }));
        capture.finish();

        let csv = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[1], "1,1,0,,0,0,0,0,0,0,0,0,0,1,100,200,300,400,500");
        assert_eq!(lines[2], "2,2,15000,15000,1,0,0,0,0,0,0,0,0,1,25,50,0,75,10");
        assert_eq!(lines[3], "3,3,25000,10000,1,0,0,0,0,0,0,0,0,1,0,0,0,0,0");
    }

    #[test]
    fn global_pso_blocked_counter_is_cumulative() {
        let before = pso_blocked_thread_us_total();
        add_pso_blocked_thread_us(0);
        assert_eq!(pso_blocked_thread_us_total(), before);
        add_pso_blocked_thread_us(125);
        assert_eq!(pso_blocked_thread_us_total(), before + 125);
    }
}
