//! The card's memory as one budget for the whole layer: what the system
//! allows, what the layer aims to stay under, and what each pool may be
//! asked to give up for it.
//!
//! The system accounts a budget of the card's own memory to the process and
//! does not refuse what goes past it: it moves the excess to the PC's
//! memory, the card then reads it from there, and frames take seconds until
//! the device is removed (two release runs on a card with a budget of
//! 7.1 GB, as a Series S: 11.8 and 13.6 GB in use at the removal). Nothing
//! of the title's sizes itself by the host's card (its budgets are constants
//! by console), so the bound is the layer's to keep. `crate::hostmem` is
//! the account of what each pool holds; this module is what is done with it.
//!
//! **The figures.** The system's budget and use ([`figures`]) are asked once
//! a frame and held: every reader in a frame goes by the same figures, and
//! a copy made on a title thread costs no call into the system. The launch
//! may name a lower budget (`larp run --card-budget`, [`ask`]): for a
//! card other programs share, and for a run on a large card that is to
//! behave as a small one.
//!
//! **The target** is the budget less a margin ([`Figures::target`]): the
//! system's budget moves by hundreds of MB while a title runs, and what no
//! pool names (the runtime's and the driver's own) grows with it. The layer
//! aims to keep the use at or under the target.
//!
//! **The classes.** A pool is of one class ([`Class`]), which says what is
//! done with it when the use nears the target, in this order:
//! - a cache is dropped (the kept mip textures, `crate::mips` `Store::trim`;
//!   free space of the layer's heaps);
//! - what can be placed in the PC's memory instead is placed there
//!   ([`may_place`], asked when a copy is made);
//! - the title's own demand is left to the title, which bounds it by its
//!   stream budget: that budget stepped down while the world ran had the
//!   title retry refused loads tens of thousands of times a frame and shed
//!   slowly, so nothing here moves it; the player can ask for coarser
//!   streamed textures (the texture detail, [`ask_texture_drop`]), which the
//!   title then streams by its own level choice;
//! - the rest is required and is never refused.
//!
//! What was given up is counted in every build and said with the account's
//! line ([`line`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::{self, Relaxed}};
use std::time::{Duration, Instant};

use crate::hostmem::Pool;

/// What may be done with a pool's memory when the use nears the target
/// (module comment), in the order it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    /// Held to save work, made again from what the title or the layer still
    /// has: dropped first.
    Cache = 0,
    /// On the card for speed, with a variant in the PC's memory.
    Placeable,
    /// What the title streams, bounded by its own stream budget.
    TitleDemand,
    /// What the title's frame cannot do without.
    Required,
}

/// Every class, in [`Class`]'s order, with its name in the line.
pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Cache, "cache"),
    (Class::Placeable, "placeable"),
    (Class::TitleDemand, "the title's streaming"),
    (Class::Required, "required"),
];

/// The class of `pool`'s memory on the card. The streamed textures are two
/// classes in one pool: the kept ones are a cache, counted apart by the
/// caller (`crate::mips::kept_bytes`).
pub(crate) fn class(pool: Pool) -> Class {
    match pool {
        Pool::Streamed | Pool::Geometry => Class::TitleDemand,
        Pool::Copies | Pool::Bind => Class::Placeable,
        Pool::Textures
        | Pool::FedHeap
        | Pool::RayTracing
        | Pool::FrameGen
        | Pool::Sharpen
        | Pool::Upload
        | Pool::ReadBack
        | Pool::Diagnostics
        | Pool::AliasPool => Class::Required,
    }
}

/// The budget the launch asked for, in bytes; 0: the system's.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The launch names a budget of the card's memory (`larp run
/// --card-budget`), in bytes: it takes the place of the system's where it
/// is lower. Call before the title runs.
pub fn ask(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    if let Some(b) = budget {
        tracing::info!("card memory: budget {} MB (--card-budget); the lower of it and the system's holds", b >> 20);
    }
}

/// The card's memory as the layer goes by it, in bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Figures {
    /// The budget: the system's, or the launch's where that is lower.
    pub(crate) budget: u64,
    /// The system's own budget.
    pub(crate) system: u64,
    /// The card's own memory in use, by the system's count.
    pub(crate) used: u64,
}

impl Figures {
    /// What the layer aims to stay under: the budget less a sixteenth of
    /// it, at least [`MARGIN_LEAST`].
    pub(crate) fn target(&self) -> u64 {
        self.budget.saturating_sub((self.budget / 16).max(MARGIN_LEAST))
    }

    /// The free space the streamed textures' heaps are held at while the
    /// use is near the target (`crate::mips` `Store::trim`): what the
    /// textures of the next frames take with no heap made. A sixteenth of
    /// the budget, between [`RESERVE_LEAST`] and [`RESERVE_MOST`].
    pub(crate) fn reserve(&self) -> u64 {
        (self.budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
    }
}

/// The least margin between the budget and the target.
const MARGIN_LEAST: u64 = 256 << 20;
/// The bounds of [`Figures::reserve`].
const RESERVE_LEAST: u64 = 256 << 20;
const RESERVE_MOST: u64 = 1 << 30;

/// How long figures are held when no frame begins (a load).
const HELD: Duration = Duration::from_millis(50);

/// The last look at the system: the frame and the time of it, what it
/// gave, the bytes of the streamed textures' heaps then, and placement
/// bytes reserved against that snapshot.
struct Look {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
    heaps: u64,
    soft_pressure: bool,
    placed_since: u64,
    /// Monotonic wrapping counter of all bytes reserved by [`may_place`], used
    /// to preserve reservations committed while a DXGI refresh runs outside
    /// [`LOOK`].
    total_reserved: u64,
    epoch: u64,
    budget_event_seq: u64,
}

#[derive(Clone, Copy)]
struct RefreshTicket {
    seen_epoch: u64,
    reserved_before: u64,
    frame: u64,
    event_seq: u64,
}

/// System figures and streamed-texture heap bytes sampled outside [`LOOK`].
struct RefreshSample {
    figures: Option<Figures>,
    heaps: u64,
}

impl Look {
    const fn empty() -> Self {
        Self {
            frame: 0,
            at: None,
            figures: None,
            heaps: 0,
            soft_pressure: false,
            placed_since: 0,
            total_reserved: 0,
            epoch: 0,
            budget_event_seq: 0,
        }
    }

    fn is_fresh(&self, frame: u64, event_seq: u64) -> bool {
        self.budget_event_seq == event_seq
            && self.at.is_some_and(|at| self.frame == frame && at.elapsed() < HELD)
    }

    fn publish_if_newer(&mut self, ticket: RefreshTicket, now: Instant, sampled: RefreshSample) -> bool {
        let newer_event = ticket.event_seq != self.budget_event_seq
            && ticket.event_seq.wrapping_sub(self.budget_event_seq) < (1u64 << 63);
        let older_event = ticket.event_seq != self.budget_event_seq && !newer_event;
        if older_event || (self.epoch != ticket.seen_epoch && !newer_event && ticket.frame <= self.frame) {
            return false;
        }
        self.figures = sampled.figures;
        self.heaps = sampled.heaps;
        self.soft_pressure = sampled.figures.is_some_and(|f| {
            f.used > f.target() || f.system.saturating_sub(f.used) < SOFT_HEADROOM_FLOOR
        });
        // Drop reservations made before the DXGI sample began while preserving
        // any committed concurrently while the sample was in flight.
        self.placed_since = self.total_reserved.wrapping_sub(ticket.reserved_before);
        self.frame = ticket.frame;
        self.at = Some(now);
        self.epoch = self.epoch.wrapping_add(1);
        self.budget_event_seq = ticket.event_seq;
        true
    }

    fn try_reserve(&mut self, bytes: u64, placeable_live: u64, place_cap: u64) -> bool {
        let Some(f) = self.figures else { return true };
        if self.soft_pressure {
            return false;
        }
        let Some(next) = self.placed_since.checked_add(bytes) else {
            return false;
        };
        let Some(placeable_room) = place_cap.checked_sub(placeable_live) else {
            return false;
        };
        let Some(total_room) = f.target().checked_sub(f.used) else {
            return false;
        };
        if next <= placeable_room && next <= total_room {
            self.placed_since = next;
            self.total_reserved = self.total_reserved.wrapping_add(bytes);
            true
        } else {
            false
        }
    }
}

static LOOK: Mutex<Look> = Mutex::new(Look::empty());
static BUDGET_EVENT_SEQ: AtomicU64 = AtomicU64::new(0);
static SOFT_PRESSURE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

const SOFT_HEADROOM_FLOOR: u64 = 1500 << 20;
const DWELL_HEADROOM_FLOOR: u64 = 1250 << 20;
const FAST_HEADROOM_FLOOR: u64 = 950 << 20;
const RECOVER_HEADROOM_FLOOR: u64 = 1900 << 20;
const DWELL_ENGAGE_MS: u64 = 1_000;
const STEP_COOLDOWN_MS: u64 = 1_000;
const RECOVER_DWELL_MS: u64 = 10_000;

#[derive(Debug, Default, Clone, Copy)]
struct HeadroomValve {
    auto_drop: u32,
    dwell_since_ms: Option<u64>,
    recover_since_ms: Option<u64>,
    last_step_ms: Option<u64>,
}

impl HeadroomValve {
    /// Evaluates single-reference live WDDM headroom `headroom = system.saturating_sub(used)` at `now_ms`.
    /// Returns `Some(new_auto_drop)` when the automatic mip-drop band steps up or down.
    fn step(&mut self, headroom: u64, now_ms: u64) -> Option<u32> {
        let cooled_down = self.last_step_ms.is_none_or(|t| now_ms.saturating_sub(t) >= STEP_COOLDOWN_MS);
        if headroom < FAST_HEADROOM_FLOOR {
            self.recover_since_ms = None;
            self.dwell_since_ms = None;
            if self.auto_drop < MOST_TEXTURE_DROP && cooled_down {
                self.auto_drop += 1;
                self.last_step_ms = Some(now_ms);
                return Some(self.auto_drop);
            }
            return None;
        }
        if headroom < DWELL_HEADROOM_FLOOR {
            self.recover_since_ms = None;
            let since = *self.dwell_since_ms.get_or_insert(now_ms);
            if self.auto_drop < MOST_TEXTURE_DROP
                && cooled_down
                && now_ms.saturating_sub(since) >= DWELL_ENGAGE_MS
            {
                self.auto_drop += 1;
                self.dwell_since_ms = None;
                self.last_step_ms = Some(now_ms);
                return Some(self.auto_drop);
            }
            return None;
        }
        self.dwell_since_ms = None;
        if headroom > RECOVER_HEADROOM_FLOOR && self.auto_drop > 0 {
            let since = *self.recover_since_ms.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) >= RECOVER_DWELL_MS {
                self.auto_drop -= 1;
                self.recover_since_ms = (self.auto_drop > 0).then_some(now_ms);
                self.last_step_ms = Some(now_ms);
                return Some(self.auto_drop);
            }
        } else {
            self.recover_since_ms = None;
        }
        None
    }
}

static VALVE: Mutex<HeadroomValve> = Mutex::new(HeadroomValve {
    auto_drop: 0,
    dwell_since_ms: None,
    recover_since_ms: None,
    last_step_ms: None,
});

fn auto_texture_drop_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        !std::env::var("LARP_AUTO_TEXTURE_DROP")
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
    })
}

fn fake_system_budget_override() -> Option<u64> {
    static FAKE: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *FAKE.get_or_init(|| {
        std::env::var("LARP_FAKE_SYSTEM_BUDGET_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&mb| mb > 0)
            .map(|mb| mb << 20)
    })
}

fn ensure_budget_watcher() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    let Some(host) = crate::host::host() else { return };
    let Some(adapter) = host.dxgi_adapter() else { return };
    STARTED.call_once(move || {
        let _ = std::thread::Builder::new()
            .name("larp-vram-watch".into())
            .spawn(move || {
                use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
                // SAFETY: plain unnamed auto-reset Win32 event.
                let Ok(event) = (unsafe { CreateEventW(None, false, false, None) }) else {
                    return;
                };
                // SAFETY: registering live event handle with live IDXGIAdapter3.
                if let Err(e) = unsafe { adapter.RegisterVideoMemoryBudgetChangeNotificationEvent(event) } {
                    tracing::warn!(error = %e, "card memory: failed to register DXGI budget-change notification event");
                    return;
                }
                tracing::info!("card memory: DXGI budget-change notification watcher active");
                loop {
                    // SAFETY: blocking wait on our live auto-reset event handle.
                    let waited = unsafe { WaitForSingleObject(event, INFINITE) };
                    if waited.0 != 0 {
                        break;
                    }
                    BUDGET_EVENT_SEQ.fetch_add(1, Ordering::Release);
                    let _ = look();
                }
            });
    });
}

/// Whether live WDDM headroom is below the 1,500 MiB soft-pressure gate or use exceeds target.
pub(crate) fn soft_pressure() -> bool {
    SOFT_PRESSURE.load(Ordering::Acquire)
}

fn sample_system() -> RefreshSample {
    let asked = ASKED.load(Relaxed);
    let fake_sys = fake_system_budget_override();
    let figures = crate::host::host().and_then(|h| h.video_memory()).map(|[raw_system, used, ..]| {
        let system = fake_sys.unwrap_or(raw_system);
        Figures {
            budget: if asked == 0 { system } else { system.min(asked) },
            system,
            used,
        }
    });
    let heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    RefreshSample { figures, heaps }
}

/// Ensures `state` holds a fresh snapshot for `(frame, event_seq)` without
/// holding the mutex across `sample()`, then runs `f` against that snapshot in
/// the same critical section. Returns `(result, Some(figures))` when this call
/// published a new snapshot.
fn with_fresh_look<R>(
    state: &Mutex<Look>,
    frame: u64,
    event_seq: u64,
    sample: impl FnOnce() -> RefreshSample,
    on_publish: impl FnOnce(&Look),
    f: impl FnOnce(&mut Look) -> R,
) -> (R, Option<Option<Figures>>) {
    let ticket = {
        let mut l = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if l.is_fresh(frame, event_seq) {
            return (f(&mut l), None);
        }
        RefreshTicket {
            seen_epoch: l.epoch,
            reserved_before: l.total_reserved,
            frame,
            event_seq,
        }
    };
    let sampled = sample();
    let now = Instant::now();
    let mut l = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let published = if l.publish_if_newer(ticket, now, sampled) {
        on_publish(&l);
        Some(l.figures)
    } else {
        None
    };
    let out = f(&mut l);
    (out, published)
}

fn record_published_look(l: &Look) {
    add(LOOKS, 1);
    if let Some(f) = l.figures
        && f.used > f.target()
    {
        add(LOOKS_OVER, 1);
    }
    SOFT_PRESSURE.store(l.soft_pressure, Ordering::Release);
}

fn after_publish(figures: Option<Figures>) {
    if let Some(f) = figures
        && auto_texture_drop_enabled()
    {
        let headroom = f.system.saturating_sub(f.used);
        let now_ms = crate::host::now_us() / 1000;
        let stepped = VALVE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .step(headroom, now_ms);
        if let Some(auto_lvl) = stepped {
            AUTO_TEXTURE_DROP.store(u64::from(auto_lvl), Relaxed);
            tracing::info!(
                auto_levels = auto_lvl,
                effective_levels = texture_drop(),
                headroom_mb = headroom >> 20,
                used_mb = f.used >> 20,
                system_budget_mb = f.system >> 20,
                "card memory: closed-loop headroom valve adjusted automatic texture mip drop"
            );
        }
    }
    crate::texheap::keep_spares(spare_blocks(figures));
}

/// The figures of this frame and the streamed textures' heaps' bytes at the
/// look that gave them; the system is asked at the first call of a frame
/// (and after [`HELD`] where none begins, or immediately on a DXGI budget
/// notification event). `None`: the system reports none.
fn look() -> (Option<Figures>, u64) {
    ensure_budget_watcher();
    let frame = crate::frame::current();
    let event_seq = BUDGET_EVENT_SEQ.load(Ordering::Acquire);
    let (out, published) = with_fresh_look(
        &LOOK,
        frame,
        event_seq,
        sample_system,
        record_published_look,
        |l| (l.figures, l.heaps),
    );
    if let Some(figures) = published {
        after_publish(figures);
    }
    out
}

/// Empty 64 MiB heaps each streamed texture pool keeps while VRAM use is at or
/// under target (1 block = 64 MiB max per pool, preventing late-read TDRs on
/// freed textures without hoarding VRAM).
pub(crate) const SPARES_ROOM: usize = 1;
/// Spare empty heaps kept while VRAM use is over target.
pub(crate) const SPARES_TIGHT: usize = 1;

pub(crate) fn spare_blocks(figures: Option<Figures>) -> usize {
    match figures {
        Some(f) if f.used <= f.target() => SPARES_ROOM,
        _ => SPARES_TIGHT,
    }
}

/// The card's memory as the layer goes by it this frame; `None`: the
/// system reports no figures.
pub(crate) fn figures() -> Option<Figures> {
    look().0
}

/// The texture detail the player asked for (`larp_game` `settings.rs`
/// `Target::TextureDetail`): how many levels below the title's choice every
/// streamed texture is asked for, 0 to 2. The title's own band choice is
/// replaced whole by one that takes this many bands off its answer
/// (`apps/larp` `hooks.rs` `stream_band`); the title then drops the
/// levels through its own jobs and sets its own views. Textures loaded
/// whole with their resource have no bands and keep every level.
static TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);
static AUTO_TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);

/// Whether the title's band choice is the layer's (`stream_band` placed).
static TEXTURE_DROP_PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The player's texture detail: `levels` below the title's choice.
pub fn ask_texture_drop(levels: u32) {
    let levels = levels.min(MOST_TEXTURE_DROP);
    if TEXTURE_DROP.swap(u64::from(levels), Relaxed) != u64::from(levels) {
        tracing::info!("card memory: streamed textures {levels} levels below the title's choice");
    }
}

/// The most levels [`ask_texture_drop`] takes: the bands are four, and the
/// coarsest stays.
const MOST_TEXTURE_DROP: u32 = 2;

/// The levels below the title's choice; read at every band the title
/// chooses (`max(user_choice, closed_loop_auto_drop)`).
pub fn texture_drop() -> u32 {
    let user = TEXTURE_DROP.load(Relaxed) as u32;
    let auto = AUTO_TEXTURE_DROP.load(Relaxed) as u32;
    user.max(auto).min(MOST_TEXTURE_DROP)
}

/// The title's band choice is the layer's: [`ask_texture_drop`] reaches it.
pub fn texture_drop_placed() {
    TEXTURE_DROP_PLACED.store(true, Relaxed);
}

/// The texture detail's line for the menu: empty when it takes effect.
pub fn texture_drop_status() -> String {
    if TEXTURE_DROP_PLACED.load(Relaxed) {
        String::new()
    } else {
        larp_core::i18n::text("status.texture_drop_inactive").to_owned()
    }
}

/// Whether the streamed textures' heaps may grow by `bytes`: the use, with
/// what those heaps grew by since the frame's look, stays at or under the
/// target. With no figures, they may.
pub(crate) fn may_grow(bytes: u64) -> bool {
    let (Some(f), at_look) = look() else { return true };
    let grown = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps.saturating_sub(at_look));
    f.used + grown + bytes <= f.target()
}

/// Whether a copy of title memory of `bytes` may be made in the card's
/// memory instead of the PC's (`crate::shadow`): with it the use stays
/// under four fifths of the budget. Copies are made as the world loads,
/// before its textures and targets are on the card: the fifth is theirs.
/// With no figures, it may. What was allowed since the frame's look is
/// counted with the use: a load makes many copies between two looks.
fn place_cap_bytes() -> u64 {
    static CAP: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        std::env::var("LARP_PLACE_CAP_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map_or(8192 << 20, |mb| if mb == 0 { u64::MAX } else { mb << 20 })
    })
}

pub(crate) fn may_place(bytes: u64) -> bool {
    ensure_budget_watcher();
    let place_cap = place_cap_bytes();
    let frame = crate::frame::current();
    let event_seq = BUDGET_EVENT_SEQ.load(Ordering::Acquire);
    let (may, published) = with_fresh_look(
        &LOOK,
        frame,
        event_seq,
        sample_system,
        record_published_look,
        |l| l.try_reserve(bytes, crate::hostmem::card_placeable_live(), place_cap),
    );
    if let Some(figures) = published {
        after_publish(figures);
    }
    may
}

/// Whether the host copies of the title's alias pool share memory as the
/// title's resources share pages (`crate::poolheap`).
/// Checked against physical adapter dedicated memory (`<= SHARE_ADAPTER_UNDER`)
/// rather than `--card-budget` so artificial budget squeezes never flip sharing
/// on by accident; `LARP_ALIAS_SHARE=1` or `0` overrides explicitly for the run.
pub(crate) fn share_pool() -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| match std::env::var("LARP_ALIAS_SHARE").ok().as_deref().map(str::trim) {
            Some("1" | "true" | "on" | "yes") => Some(true),
            Some("0" | "false" | "off" | "no") => Some(false),
            _ => None,
        });
    static BY_ADAPTER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ASKED.unwrap_or_else(|| match BY_ADAPTER.get() {
        Some(&share) => share,
        None => {
            let Some(host) = crate::host::host() else { return false };
            let phys = host.adapter_memory();
            *BY_ADAPTER.get_or_init(|| {
                if phys > 0 {
                    phys <= SHARE_ADAPTER_UNDER
                } else {
                    figures().is_some_and(|f| f.system < SHARE_ADAPTER_UNDER)
                }
            })
        }
    })
}

/// Physical adapter VRAM ceiling (`17 GiB`) at or below which alias-pool sharing
/// defaults on (covers all 8, 10, 12, and 16 GiB adapters including RX 9070 XT).
const SHARE_ADAPTER_UNDER: u64 = 17 << 30;

// What was given up and what went past the target, since the last line.
const LOOKS: usize = 0;
const LOOKS_OVER: usize = 1;
/// Kept textures dropped for the target, and their bytes.
pub(crate) const KEPT_DROPPED: usize = 2;
pub(crate) const KEPT_DROPPED_BYTES: usize = 3;
/// Textures placed in a heap made past the target (no room in the heaps
/// there were), and textures larger than a heap, given one of their own.
pub(crate) const PAST_TARGET: usize = 4;
pub(crate) const OWN_HEAP: usize = 5;
/// Streamed textures placed; those of them placed on 4 KiB, and the bytes
/// that took less than the default alignment would have
/// (`crate::texheap`).
pub(crate) const PLACED: usize = 6;
pub(crate) const PLACED_SMALL: usize = 7;
pub(crate) const PLACED_SMALL_SAVED: usize = 8;
const COUNTS: usize = 9;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts `n` of `what` (one of the constants above).
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

/// The budget's part of the account's line (`crate::hostmem` `line`), with
/// `kept` bytes of kept textures and the account `a`; the counts are since
/// the last call.
pub(crate) fn line(a: &crate::hostmem::Account, kept: u64) -> String {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let mb = |b: u64| b >> 20;
    let Some(f) = figures() else {
        return "; the card's budget: the system reports no figures, so nothing is bounded".to_owned();
    };
    let mut by = [0u64; CLASSES.len()];
    for (pool, bytes) in a.largest(crate::hostmem::Place::Card) {
        by[class(pool) as usize] += bytes;
    }
    // The kept textures are the streamed pool's cache; the heaps' free
    // space is nobody's.
    let kept = kept.min(by[Class::TitleDemand as usize]);
    by[Class::TitleDemand as usize] -= kept;
    by[Class::Cache as usize] += kept + a.free[crate::hostmem::Place::Card as usize];
    let named: u64 = by.iter().sum();
    by[Class::Required as usize] += f.used.saturating_sub(named);
    let classes = CLASSES.iter().map(|&(class, name)| format!("{name} {}", mb(by[class as usize]))).collect::<Vec<_>>().join(", ");
    let heaps = crate::texheap::blocks().map_or(String::new(), |[blocks, pooled, all, spare]| {
        format!(
            "; the streamed textures' heaps: {blocks} of {} MB, {spare} of them empty and kept, {} MB in heaps of one texture",
            mb(crate::texheap::BLOCK),
            mb(all.saturating_sub(pooled))
        )
    });
    format!(
        "; the card's budget: target {} of a budget of {}{}, the use {} it by {}; by class: {classes} (what no pool names \
         is with the required){heaps}; since the last line: {} of {} looks over the target, {} kept textures dropped for \
         it ({} MB), {} textures placed in a heap made past it, {} given a heap of their own; of {} streamed textures \
         placed {} on 4 KiB, {} MB less than at 64 KiB",
        mb(f.target()),
        mb(f.budget),
        if f.budget < f.system { " (--card-budget)" } else { "" },
        if f.used > f.target() { "over" } else { "under" },
        mb(f.used.abs_diff(f.target())),
        c[LOOKS_OVER],
        c[LOOKS],
        c[KEPT_DROPPED],
        mb(c[KEPT_DROPPED_BYTES]),
        c[PAST_TARGET],
        c[OWN_HEAP],
        c[PLACED],
        c[PLACED_SMALL],
        mb(c[PLACED_SMALL_SAVED]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headroom_valve_respects_dwell_fast_band_cooldown_and_recovery() {
        let mb = |n: u64| n << 20;
        let mut v = HeadroomValve::default();

        // Dwell band (1,100 MiB): must NOT fire at 0 ms or 900 ms, fires at 1,000 ms.
        assert_eq!(v.step(mb(1100), 100), None);
        assert_eq!(v.step(mb(1100), 1000), None);
        assert_eq!(v.step(mb(1100), 1100), Some(1));

        // Cooldown prevents double-stepping inside 1,000 ms even in fast band (< 950 MiB).
        assert_eq!(v.step(mb(800), 1500), None);
        assert_eq!(v.step(mb(800), 2100), Some(2));
        // Capped at MOST_TEXTURE_DROP (2).
        assert_eq!(v.step(mb(700), 4000), None);

        // Recovery requires > 1,900 MiB continuously for 10,000 ms.
        assert_eq!(v.step(mb(2100), 5000), None);
        assert_eq!(v.step(mb(2100), 14_999), None);
        // Dip into neutral deadband (1,700 MiB) resets recovery timer.
        assert_eq!(v.step(mb(1700), 15_000), None);
        assert_eq!(v.step(mb(2100), 16_000), None);
        assert_eq!(v.step(mb(2100), 26_000), Some(1));
        assert_eq!(v.step(mb(2100), 36_000), Some(0));
    }

    #[test]
    fn target_subtracts_one_sixteenth_with_minimum_margin() {
        let mb = |n: u64| n << 20;
        let f = Figures { budget: mb(12_800), system: mb(13_700), used: mb(10_000) };
        assert_eq!(f.target(), mb(12_000));
    }

    #[test]
    fn only_one_racing_request_can_take_the_last_bytes() {
        let mb = |n: u64| n << 20;
        let f = Figures { budget: mb(12_800), system: mb(16_000), used: mb(12_000) - 8 };
        let state = Mutex::new(Look::empty());
        let (_, published) = with_fresh_look(
            &state,
            1,
            0,
            || RefreshSample { figures: Some(f), heaps: 0 },
            |_| {},
            |_| (),
        );
        assert!(published.is_some());

        let barrier = std::sync::Barrier::new(8);
        let winners = std::thread::scope(|s| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        barrier.wait();
                        with_fresh_look(
                            &state,
                            1,
                            0,
                            || unreachable!("fresh snapshot must not resample"),
                            |_| {},
                            |l| l.try_reserve(8, 0, mb(8192)),
                        )
                        .0
                    })
                })
                .collect();
            workers.into_iter().map(|w| usize::from(w.join().unwrap())).sum::<usize>()
        });
        assert_eq!(winners, 1);
        let mut l = state.lock().unwrap();
        assert_eq!(l.placed_since, 8);
        assert!(!l.try_reserve(1, 0, mb(8192)));
        assert_eq!(l.placed_since, 8);
    }

    #[test]
    fn enforces_both_total_target_and_placeable_cap_independently() {
        let mb = |n: u64| n << 20;
        let state = Mutex::new(Look::empty());

        // Placeable cap binds while total target still has 6 GiB of room.
        let f1 = Figures { budget: mb(12_800), system: mb(16_000), used: mb(6_000) };
        with_fresh_look(&state, 1, 0, || RefreshSample { figures: Some(f1), heaps: 0 }, |_| {}, |_| ());
        let barrier = std::sync::Barrier::new(8);
        let placeable_live = mb(8_192) - 8;
        let winners = std::thread::scope(|s| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        barrier.wait();
                        with_fresh_look(
                            &state,
                            1,
                            0,
                            || unreachable!("fresh snapshot must not resample"),
                            |_| {},
                            |l| l.try_reserve(8, placeable_live, mb(8_192)),
                        )
                        .0
                    })
                })
                .collect();
            workers.into_iter().map(|w| usize::from(w.join().unwrap())).sum::<usize>()
        });
        assert_eq!(winners, 1);
        assert_eq!(state.lock().unwrap().placed_since, 8);
        assert!(!state.lock().unwrap().try_reserve(1, placeable_live, mb(8_192)));

        // Total target still binds when placeable cap is uncapped (u64::MAX).
        let f2 = Figures { budget: mb(12_800), system: mb(16_000), used: mb(11_990) };
        with_fresh_look(&state, 2, 0, || RefreshSample { figures: Some(f2), heaps: 0 }, |_| {}, |_| ());
        assert!(state.lock().unwrap().try_reserve(mb(10), mb(10_000), u64::MAX));
        assert!(!state.lock().unwrap().try_reserve(1, mb(10_000), u64::MAX));

        // Soft-pressure headroom floor (< 1,500 MiB) rejects even when used <= target().
        let f3 = Figures { budget: mb(12_800), system: mb(12_800), used: mb(11_500) };
        with_fresh_look(&state, 3, 0, || RefreshSample { figures: Some(f3), heaps: 0 }, |_| {}, |_| ());
        {
            let mut l = state.lock().unwrap();
            assert!(l.soft_pressure);
            assert!(!l.try_reserve(0, 0, u64::MAX));
            assert!(!l.try_reserve(1, 0, u64::MAX));
        }

        // Missing figures allow placement without charging placed_since.
        with_fresh_look(&state, 4, 0, || RefreshSample { figures: None, heaps: 0 }, |_| {}, |_| ());
        {
            let mut l = state.lock().unwrap();
            assert!(!l.soft_pressure);
            assert!(l.try_reserve(mb(64), mb(9_000), mb(8_192)));
            assert_eq!(l.placed_since, 0);
        }
    }

    #[test]
    fn rejects_overflow_and_over_cap_without_mutating_state() {
        let mb = |n: u64| n << 20;
        let mut l = Look::empty();
        assert!(l.publish_if_newer(
            RefreshTicket { seen_epoch: 0, reserved_before: 0, frame: 1, event_seq: 0 },
            Instant::now(),
            RefreshSample {
                figures: Some(Figures { budget: mb(12_800), system: mb(16_000), used: mb(10_000) }),
                heaps: 0,
            },
        ));
        assert!(l.try_reserve(8, 0, u64::MAX));
        assert_eq!(l.placed_since, 8);

        // placed_since + bytes overflow.
        assert!(!l.try_reserve(u64::MAX, 0, u64::MAX));
        assert_eq!(l.placed_since, 8);

        // placeable_live > place_cap must reject even for 0 bytes.
        assert!(!l.try_reserve(0, 25, 24));
        assert_eq!(l.placed_since, 8);

        // placeable_live + bytes overflow against u64::MAX cap.
        let mut l_max = Look::empty();
        assert!(l_max.publish_if_newer(
            RefreshTicket { seen_epoch: 0, reserved_before: 0, frame: 1, event_seq: 0 },
            Instant::now(),
            RefreshSample {
                figures: Some(Figures { budget: u64::MAX, system: u64::MAX, used: 0 }),
                heaps: 0,
            },
        ));
        assert!(!l_max.try_reserve(u64::MAX, 8, u64::MAX));
        assert_eq!(l_max.placed_since, 0);

        // used > target() must reject even for 0 bytes.
        assert!(l.publish_if_newer(
            RefreshTicket { seen_epoch: l.epoch, reserved_before: l.total_reserved, frame: 2, event_seq: 0 },
            Instant::now(),
            RefreshSample {
                figures: Some(Figures { budget: mb(12_800), system: mb(16_000), used: mb(12_001) }),
                heaps: 0,
            },
        ));
        assert!(!l.try_reserve(0, 0, u64::MAX));
        assert_eq!(l.placed_since, 0);
    }

    #[test]
    fn refresh_resets_prior_reservations_preserves_in_flight_and_ignores_stale_racers() {
        let mb = |n: u64| n << 20;
        let state = Mutex::new(Look::empty());
        let f1 = Figures { budget: mb(12_800), system: mb(16_000), used: mb(10_000) };
        with_fresh_look(&state, 1, 0, || RefreshSample { figures: Some(f1), heaps: 0 }, |_| {}, |_| ());
        assert!(state.lock().unwrap().try_reserve(mb(200), 0, mb(8_192)));
        assert_eq!(state.lock().unwrap().placed_since, mb(200));

        // A reservation made on frame 1 while frame 2's DXGI query is in flight
        // must survive the refresh, while the pre-refresh 200 MiB is cleared.
        let entered_sample = std::sync::Barrier::new(2);
        let reserved_done = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            let refresher = s.spawn(|| {
                with_fresh_look(
                    &state,
                    2,
                    0,
                    || {
                        entered_sample.wait();
                        reserved_done.wait();
                        RefreshSample {
                            figures: Some(Figures { budget: mb(12_800), system: mb(16_000), used: mb(10_200) }),
                            heaps: 0,
                        }
                    },
                    |_| {},
                    |l| l.placed_since,
                )
            });
            entered_sample.wait();
            let (ok, pub_r) = with_fresh_look(
                &state,
                1,
                0,
                || unreachable!("frame 1 is still fresh until frame 2 publishes"),
                |_| {},
                |l| l.try_reserve(mb(50), 0, mb(8_192)),
            );
            assert!(ok);
            assert!(pub_r.is_none());
            reserved_done.wait();
            let (placed_after, published) = refresher.join().unwrap();
            assert!(published.is_some());
            assert_eq!(placed_after, mb(50));
        });
        assert_eq!(state.lock().unwrap().placed_since, mb(50));

        // Quiet refresh on frame 3 clears placed_since to 0.
        let (_, published) = with_fresh_look(
            &state,
            3,
            0,
            || RefreshSample { figures: Some(f1), heaps: 0 },
            |_| {},
            |_| (),
        );
        assert!(published.is_some());
        assert_eq!(state.lock().unwrap().placed_since, 0);

        // Two concurrent refreshes on frame 4: loser must not overwrite winner
        // or clear reservations committed after the winner published.
        let both_sampling = std::sync::Barrier::new(2);
        let release_loser = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            let winner = s.spawn(|| {
                with_fresh_look(
                    &state,
                    4,
                    0,
                    || {
                        both_sampling.wait();
                        RefreshSample {
                            figures: Some(Figures { budget: mb(12_800), system: mb(16_000), used: mb(11_000) }),
                            heaps: 0,
                        }
                    },
                    |_| {},
                    |l| l.figures.unwrap().used,
                )
            });
            let loser = s.spawn(|| {
                with_fresh_look(
                    &state,
                    4,
                    0,
                    || {
                        both_sampling.wait();
                        release_loser.wait();
                        RefreshSample {
                            figures: Some(Figures { budget: mb(12_800), system: mb(16_000), used: mb(9_000) }),
                            heaps: 0,
                        }
                    },
                    |_| {},
                    |l| l.figures.unwrap().used,
                )
            });
            let (winner_used, winner_pub) = winner.join().unwrap();
            assert!(winner_pub.is_some());
            assert_eq!(winner_used, mb(11_000));
            assert!(state.lock().unwrap().try_reserve(mb(100), 0, mb(8_192)));
            release_loser.wait();
            let (loser_used, loser_pub) = loser.join().unwrap();
            assert!(loser_pub.is_none());
            assert_eq!(loser_used, mb(11_000));
        });
        assert_eq!(state.lock().unwrap().placed_since, mb(100));

        // Newer DXGI budget event supersedes same-frame snapshot; older event cannot overwrite it.
        let (_, ev_pub) = with_fresh_look(
            &state,
            4,
            1,
            || RefreshSample {
                figures: Some(Figures { budget: mb(12_800), system: mb(16_000), used: mb(11_200) }),
                heaps: 0,
            },
            |_| {},
            |_| (),
        );
        assert!(ev_pub.is_some());
        let mut l = state.lock().unwrap();
        assert_eq!(l.figures.unwrap().used, mb(11_200));
        let stale_ticket = RefreshTicket {
            seen_epoch: l.epoch,
            reserved_before: l.total_reserved,
            frame: 5,
            event_seq: 0,
        };
        assert!(!l.publish_if_newer(
            stale_ticket,
            Instant::now(),
            RefreshSample { figures: Some(f1), heaps: 0 },
        ));
        assert_eq!(l.figures.unwrap().used, mb(11_200));
    }
}
