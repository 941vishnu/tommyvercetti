//! Which of the host's processors the title runs on.
//!
//! The console is uniform: eight cores of one kind with two hardware
//! threads each, seven of them the title's, which are the fourteen
//! processors its masks count. The title places its threads by those
//! numbers with `SetThreadGroupAffinity`, its only placement call (the five
//! recording threads share 8 to 12). On the console that only keeps groups
//! of threads apart; it says nothing about which of a host's cores are the
//! better ones, and a host has kinds: cores with a larger shared cache, or
//! cores of a faster class.
//!
//! `LARP_CORES` says what is done:
//! - `fast`, the default: the threads that run the title are bound to the
//!   host's better cores ([`better`]), with the layer's threads that do a
//!   frame's work beside them, and the title's masks are not passed on: the
//!   host's scheduler spreads those threads over those cores. Every other
//!   thread runs on all the processors the process was started with, so
//!   that compiles and writes do not take processors from the title's
//!   threads while the others idle: the layer's pipeline workers, its
//!   writers and watchers, the emulated console units (storage, XMA), and
//!   the host libraries' threads (the host D3D12's, the card driver's, the
//!   host's thread pool). The process itself is not bound: a thread's mask
//!   must lie inside its process's. A new thread starts with its process's
//!   mask, not its creator's (on Windows; Wine's server does the same), so
//!   each thread is bound by itself, before it runs anything of its own:
//!   - the title's main thread first thing (`spawn_main`'s start, [`title_thread`]);
//!   - every thread a title image creates: the title's `CreateThread` is
//!     this module's, which creates it suspended and binds it ([`CreateThread`]);
//!   - the layer's threads that run title code (the task queues' workers,
//!     delayed deliveries and completions, input callbacks, suspend
//!     routines) as each starts ([`title_thread`]);
//!   - the layer's frame threads as each starts (`larp_gpu::on_frame_thread`).
//!
//!   A mask a title image gives a thread with `SetThreadAffinityMask` (the
//!   video library's, for its own threads: one console processor) is not
//!   passed on either ([`SetThreadAffinityMask`]): it would take the thread
//!   off those cores, or put it on one processor of them.
//!
//!   A thread the card driver starts from the host's own side under Proton
//!   is not a Windows thread: it takes its creator's mask (Linux), which is
//!   all of the process's processors unless a bound thread created it. A host
//!   whose cores are all alike to the process binds nothing.
//! - `title`: the process is not bound, and a mask of console processors is
//!   translated: each console processor is one host core, taken in the
//!   host's order, and the thread may run on every hardware thread of the
//!   cores its mask names. (The call as it was put the five recording
//!   threads on two cores and a half on Windows, which numbers a core's two
//!   hardware threads next to each other: the other hardware thread of a
//!   recording thread's core busy for 76 to 84% of its running time, kernel
//!   traces.) A host that cannot give each console processor
//!   a core of its own gets no placement.
//! - `free`: nothing is bound and no mask is passed on.
#![allow(non_snake_case)]
// Title code calls this through its import table, passing pointers the real
// API would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Mutex, OnceLock};

use crate::modules::files::host;
use crate::{HleModule, hle_export};

/// `GROUP_AFFINITY`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GroupAffinity {
    mask: usize,
    group: u16,
    reserved: [u16; 3],
}

/// Processors the console gives a title, numbered from 0.
const CONSOLE_PROCESSORS: usize = 14;

/// Why the host has no core for each console processor.
#[derive(Clone, Copy)]
enum NoCores {
    /// The host would not describe its cores.
    NotTold,
    /// Its processors are in more than one group: a thread's mask names
    /// processors of one group only.
    Groups,
    /// It has this many cores of its fastest kind, fewer than the console
    /// has processors.
    Few(usize),
}

/// The host's cores of its fastest kind in the host's order, as the mask of
/// each core's processors: the first [`CONSOLE_PROCESSORS`] of them, one
/// for each console processor.
fn cores() -> &'static Result<[u64; CONSOLE_PROCESSORS], NoCores> {
    static CORES: OnceLock<Result<[u64; CONSOLE_PROCESSORS], NoCores>> = OnceLock::new();
    CORES.get_or_init(|| {
        let cores = host_cores();
        match &cores {
            Ok(cores) => tracing::info!(
                "thread placement: a console processor is a host core; console processors 0 to {} are the host's \
                 processors {}",
                CONSOLE_PROCESSORS - 1,
                cores.iter().map(|&core| listed(core)).collect::<Vec<_>>().join(", ")
            ),
            Err(why) => tracing::info!(
                "thread placement: the host has no core for each of the console's {CONSOLE_PROCESSORS} processors \
                 ({}); the title's placement of its threads is not passed on",
                match why {
                    NoCores::NotTold => "it would not describe its cores".to_owned(),
                    NoCores::Groups => "its processors are in more than one group".to_owned(),
                    NoCores::Few(cores) => format!("it has {cores} cores of its fastest kind"),
                }
            ),
        }
        cores
    })
}

/// `RelationProcessorCore`.
const CORE: u32 = 0;
/// `RelationCache`.
const CACHE: u32 = 2;

/// The host's description of itself by `relation`
/// (`GetLogicalProcessorInformationEx`): of each entry, its bytes.
fn described(relation: u32) -> Option<Vec<Vec<u8>>> {
    let describe = host!("kernel32.dll", "GetLogicalProcessorInformationEx": extern "system" fn(u32, *mut u8, *mut u32) -> i32);
    let mut len = 0u32;
    describe(relation, std::ptr::null_mut(), &mut len);
    // (In 8-byte words: the entries hold 8-byte masks.)
    let mut words = vec![0u64; (len as usize).div_ceil(8)];
    if len == 0 || describe(relation, words.as_mut_ptr().cast(), &mut len) == 0 {
        return None;
    }
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).take(len as usize).collect();
    let mut entries = Vec::new();
    let mut at = 0;
    while at + 8 <= bytes.len() {
        let size = word(&bytes, at + 4, 4) as usize;
        if size < 8 || at + size > bytes.len() {
            return None;
        }
        if word(&bytes, at, 4) as u32 == relation {
            entries.push(bytes[at..at + size].to_vec());
        }
        at += size;
    }
    Some(entries)
}

/// The `n` bytes of `bytes` at `at` as a number.
fn word(bytes: &[u8], at: usize, n: usize) -> u64 {
    bytes[at..at + n].iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b))
}

/// The host's cores: of each, its efficiency class and its processors.
fn classed_cores() -> Result<Vec<(u8, u64)>, NoCores> {
    /// A `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX` of a core with one group:
    /// relationship and size, flags, efficiency class, 20 reserved bytes,
    /// the group count at 30, the group's mask at 32 and its number at 40.
    const ENTRY: usize = 48;
    let mut found = Vec::new();
    for entry in described(CORE).ok_or(NoCores::NotTold)? {
        if entry.len() < ENTRY {
            return Err(NoCores::NotTold);
        }
        if word(&entry, 30, 2) != 1 || word(&entry, 40, 2) != 0 {
            return Err(NoCores::Groups);
        }
        found.push((entry[9], word(&entry, 32, 8)));
    }
    Ok(found)
}

/// Three-zone CPU topology layout (`title`, `submit`, `offload`) computed
/// from physical core masks and L3 cache domains:
/// - `title`: primary CCD cores for Xbox title & subrender threads (7 physical
///   cores / 14 threads on an 8-core CCD0, matching Xbox Series X's 7 title
///   cores inside one 96 MB 3D V-Cache slice with zero cross-CCD spinlocks).
/// - `submit`: dedicated physical core inside the *same* primary CCD L3 domain
///   for the critical-path D3D12 submission lane (`LARP_SUBMIT_CORE=0` disables
///   carve-out), so `Host::submit` reads title memory from shared CCD0 L3 with
///   zero SMT/core contention from title workers.
/// - `offload`: secondary CCD (`CCD1`, e.g. 96 MB 3D V-Cache cores 8-15 on
///   Ryzen 9 9950X3D2) for Frame Gen pacer, relay/lander/reaper, parallel
///   wide-copy workers, DirectStorage decompression, and PSO compilers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Zones {
    title: u64,
    submit: Option<u64>,
    offload: Option<u64>,
}

fn compute_zones(
    allowed: u64,
    fast_cores: &[u64],
    caches: &[(u64, u64)],
    carve_submit: bool,
) -> Option<Zones> {
    let fast = fast_cores.iter().copied().fold(0u64, |a, m| a | m) & allowed;
    if fast == 0 {
        return None;
    }
    let largest = caches.iter().map(|c| c.0).max();
    let mut primary_domains: Vec<u64> = caches
        .iter()
        .filter(|c| Some(c.0) == largest && (c.1 & fast) != 0)
        .map(|c| c.1 & fast)
        .collect();
    // Prefer the domain containing CPU 0 first, then lowest bit index.
    primary_domains.sort_unstable_by_key(|&m| ((m & 1) == 0, m.trailing_zeros()));
    primary_domains.dedup();

    let primary = match primary_domains.as_slice() {
        // Symmetric multi-CCD (e.g. Ryzen 9 9950X3D2: 2 x 96 MB L3 CCDs) where
        // one CCD fits the console's 14 logical processors.
        [first, _, ..] if first.count_ones() as usize >= CONSOLE_PROCESSORS => *first,
        // Asymmetric X3D (e.g. 9950X3D: 96 MB CCD0 + 32 MB CCD1) where `primary`
        // is smaller than `allowed`.
        [only] if *only != allowed => *only,
        _ if fast != allowed => fast,
        _ => return None,
    };

    let offload = {
        let rest = allowed & !primary;
        (rest != 0).then_some(rest)
    };

    // Carve the highest physical core inside `primary` for the critical-path
    // submission lane whenever `primary` has >= 8 physical cores (leaving >= 7
    // physical cores / 14 threads for title + subrender workers, matching Xbox).
    let mut primary_cores: Vec<u64> = fast_cores
        .iter()
        .copied()
        .map(|c| c & primary)
        .filter(|&c| c != 0)
        .collect();
    primary_cores.sort_unstable_by_key(|c| c.trailing_zeros());
    primary_cores.dedup();

    let (title, submit) = if carve_submit && primary_cores.len() >= 8 {
        let dedicated = *primary_cores.last().unwrap();
        (primary & !dedicated, Some(dedicated))
    } else {
        (primary, None)
    };

    Some(Zones { title, submit, offload })
}

/// What `LARP_CORES` asks for (the module's text).
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Fast,
    Title,
    Free,
}

/// Controlled 5-arm thread placement experiment (`LARP_PLACEMENT_ARM`).
/// Keeps `title` (`0-13`) and `submit` (`14-15`) fixed across every arm while
/// moving helper roles step-by-step onto `CCD0`, or isolating everything to
/// `CCD0` (`single-ccd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arm {
    Current,
    WideCcd0,
    WideRelayCcd0,
    WideRelayTexCcd0,
    SingleCcd,
}

impl Arm {
    fn parse(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            None | Some("" | "wide-relay-ccd0") => Arm::WideRelayCcd0,
            Some("current") => Arm::Current,
            Some("wide-ccd0") => Arm::WideCcd0,
            Some("wide-relay-tex-ccd0") => Arm::WideRelayTexCcd0,
            Some("single-ccd") => Arm::SingleCcd,
            Some(other) => {
                tracing::warn!(
                    arm = other,
                    "thread placement: unknown LARP_PLACEMENT_ARM={other}; using wide-relay-ccd0"
                );
                Arm::WideRelayCcd0
            }
        }
    }

    fn from_env() -> Self {
        Self::parse(std::env::var("LARP_PLACEMENT_ARM").ok().as_deref())
    }

    fn name(self) -> &'static str {
        match self {
            Arm::Current => "current",
            Arm::WideCcd0 => "wide-ccd0",
            Arm::WideRelayCcd0 => "wide-relay-ccd0",
            Arm::WideRelayTexCcd0 => "wide-relay-tex-ccd0",
            Arm::SingleCcd => "single-ccd",
        }
    }
}

fn arm() -> Arm {
    static ARM: OnceLock<Arm> = OnceLock::new();
    *ARM.get_or_init(Arm::from_env)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RoleMasks {
    wide: u64,
    relay: u64,
    texture: u64,
    pacer: u64,
    background: u64,
}

fn arm_masks(zones: Zones, arm: Arm) -> RoleMasks {
    let primary_all = zones.title | zones.submit.unwrap_or(0);
    let submit_mask = zones.submit.unwrap_or(zones.title);
    let offload_mask = zones.offload.unwrap_or(primary_all);
    match arm {
        Arm::Current => RoleMasks {
            wide: offload_mask,
            relay: offload_mask,
            texture: offload_mask,
            pacer: offload_mask,
            background: offload_mask,
        },
        Arm::WideCcd0 => RoleMasks {
            wide: primary_all,
            relay: offload_mask,
            texture: offload_mask,
            pacer: offload_mask,
            background: offload_mask,
        },
        Arm::WideRelayCcd0 => RoleMasks {
            wide: primary_all,
            relay: submit_mask,
            texture: offload_mask,
            pacer: offload_mask,
            background: offload_mask,
        },
        Arm::WideRelayTexCcd0 => RoleMasks {
            wide: primary_all,
            relay: submit_mask,
            texture: primary_all,
            pacer: offload_mask,
            background: offload_mask,
        },
        Arm::SingleCcd => RoleMasks {
            wide: primary_all,
            relay: submit_mask,
            texture: primary_all,
            pacer: primary_all,
            background: primary_all,
        },
    }
}

/// The mode, read when first asked ([`start`]).
fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("LARP_CORES").as_deref().map(str::trim) {
            Ok("title") => Mode::Title,
            Ok("free") => Mode::Free,
            Ok("fast") | Err(_) => Mode::Fast,
            Ok(other) => {
                tracing::warn!("thread placement: LARP_CORES={other} is none of fast, title and free; fast is used");
                Mode::Fast
            }
        };
        if mode == Mode::Free {
            tracing::info!("thread placement: LARP_CORES=free; nothing is bound");
        }
        mode
    })
}

fn host_zones() -> Option<Zones> {
    static ZONES: OnceLock<Option<Zones>> = OnceLock::new();
    *ZONES.get_or_init(|| {
        if mode() != Mode::Fast {
            return None;
        }
        let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
        let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
        let (mut allowed, mut system) = (0usize, 0usize);
        if get(process, &mut allowed, &mut system) == 0 {
            tracing::warn!("thread placement: the host would not say the process's processors; nothing is bound");
            return None;
        }
        let Ok(cores) = classed_cores() else {
            tracing::info!("thread placement: the host does not describe its cores in one group; nothing is bound");
            return None;
        };
        let Some(fastest) = cores.iter().map(|core| core.0).max() else {
            return None;
        };
        let fast_cores: Vec<u64> = cores
            .iter()
            .filter(|core| core.0 == fastest && core.1 != 0)
            .map(|core| core.1)
            .collect();
        const ENTRY: usize = 56;
        let caches: Vec<(u64, u64)> = described(CACHE)
            .unwrap_or_default()
            .iter()
            .filter(|entry| entry.len() >= ENTRY && entry[8] == 3 && word(entry, 48, 2) == 0)
            .map(|entry| (word(entry, 12, 4), word(entry, 40, 8)))
            .collect();
        let carve_submit = std::env::var_os("LARP_SUBMIT_CORE")
            .is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("off"));
        let Some(zones) = compute_zones(allowed as u64, &fast_cores, &caches, carve_submit) else {
            tracing::info!(
                processors = listed(allowed as u64),
                "thread placement: the host's cores are all alike to the process; nothing is bound"
            );
            return None;
        };
        let selected_arm = arm();
        let roles = arm_masks(zones, selected_arm);
        tracing::info!(
            arm = selected_arm.name(),
            title_cores = listed(zones.title),
            submit_core = zones.submit.map_or_else(|| "shared".to_owned(), listed),
            offload_ccd = zones.offload.map_or_else(|| "shared".to_owned(), listed),
            wide_cores = listed(roles.wide),
            relay_cores = listed(roles.relay),
            texture_cores = listed(roles.texture),
            background_cores = listed(roles.background),
            allowed = listed(allowed as u64),
            "thread placement: 3-zone L3 topology active (CCD0 title + dedicated CCD0 submit lane + arm-routed helpers)"
        );
        Some(zones)
    })
}

/// Reads the mode and, in [`Mode::Fast`], binds title, submit-lane, pacer,
/// role-specific frame helpers, and background worker threads to their L3 zones.
pub fn start() {
    if host_zones().is_some() {
        larp_gpu::on_frame_thread(frame_thread);
        larp_gpu::on_submit_thread(submit_thread);
        larp_gpu::on_pacer_thread(pacer_thread);
        larp_gpu::on_background_thread(background_thread);
        larp_gpu::on_wide_thread(wide_thread);
        larp_gpu::on_relay_thread(relay_thread);
        larp_gpu::on_texture_thread(texture_thread);
        #[cfg(feature = "diagnostics")]
        larp_gpu::on_report(report);
    }
}

fn bound_to() -> Option<usize> {
    host_zones().map(|z| z.title as usize)
}

/// Whose a bound thread is.
#[derive(Clone, Copy)]
enum Side {
    Title = 0,
    Layer = 1,
}

/// Threads bound so far: the title's, the layer's frame/submit/offload threads;
/// and binds the host refused.
static BOUND_THREADS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn bind_mask(thread: *mut c_void, mask: u64, side: Side) {
    let set = host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize);
    if set(thread, mask as usize) == 0 {
        if BOUND_THREADS[2].fetch_add(1, Relaxed) == 0 {
            tracing::warn!(
                error = %std::io::Error::last_os_error(),
                "thread placement: the host refused to bind a thread; it runs on all of the process's processors"
            );
        }
        return;
    }
    BOUND_THREADS[side as usize].fetch_add(1, Relaxed);
}

/// Binds `thread` to the primary title cores (`Zone 1`), if any.
fn bind(thread: *mut c_void, side: Side) {
    let Some(zones) = host_zones() else { return };
    bind_mask(thread, zones.title, side);
}

fn raise_above_normal(thread: *mut c_void) {
    const THREAD_PRIORITY_ABOVE_NORMAL: i32 = 1;
    let set_prio = host!("kernel32.dll", "SetThreadPriority": extern "system" fn(*mut c_void, i32) -> i32);
    let _ = set_prio(thread, THREAD_PRIORITY_ABOVE_NORMAL);
}

fn current_thread() -> *mut c_void {
    host!("kernel32.dll", "GetCurrentThread": extern "system" fn() -> *mut c_void)()
}

/// Binds the calling thread, one that runs title code, to `Zone 1` (`CCD0`
/// title cores). Called first by such a thread.
pub fn title_thread() {
    bind(current_thread(), Side::Title);
}

/// Binds a critical-path submission lane thread (`title: submits`,
/// `larp-late-wait`, `larp-value-wait`) to `Zone 2` (dedicated `CCD0` core
/// sharing L3 with title memory) and raises it to `ABOVE_NORMAL`.
pub fn submit_thread() {
    let Some(zones) = host_zones() else { return };
    let thread = current_thread();
    bind_mask(thread, zones.submit.unwrap_or(zones.title), Side::Layer);
    raise_above_normal(thread);
}

/// Binds the FSR/DLSS Frame Generation pacer thread according to `LARP_PLACEMENT_ARM`
/// at `ABOVE_NORMAL` priority so interpolated frames present on schedule.
pub fn pacer_thread() {
    let Some(zones) = host_zones() else { return };
    let thread = current_thread();
    let roles = arm_masks(zones, arm());
    bind_mask(thread, roles.pacer, Side::Layer);
    raise_above_normal(thread);
}

/// Binds shadow copy/merge workers (`larp-wide-*`) according to `LARP_PLACEMENT_ARM`.
fn wide_thread() {
    let Some(zones) = host_zones() else { return };
    let roles = arm_masks(zones, arm());
    bind_mask(current_thread(), roles.wide, Side::Layer);
}

/// Binds GPU flight landing and command-list recycling threads (`larp-relay`, `larp-land`)
/// according to `LARP_PLACEMENT_ARM`.
fn relay_thread() {
    let Some(zones) = host_zones() else { return };
    let roles = arm_masks(zones, arm());
    bind_mask(current_thread(), roles.relay, Side::Layer);
}

/// Binds late texture detile/upload thread (`larp-textures`) according to `LARP_PLACEMENT_ARM`.
fn texture_thread() {
    let Some(zones) = host_zones() else { return };
    let roles = arm_masks(zones, arm());
    bind_mask(current_thread(), roles.texture, Side::Layer);
}

/// Fallback binder for generic `frame_thread` callers.
fn frame_thread() {
    let Some(zones) = host_zones() else { return };
    bind_mask(current_thread(), zones.offload.unwrap_or(zones.title), Side::Layer);
}

/// Binds heavy background workers (`dstorage`, `larp-pipelines-*`,
/// `larp-pipeline-blobs`, `larp-reaper`, `xasync`, audio) according to `LARP_PLACEMENT_ARM`.
pub fn background_thread() {
    let Some(zones) = host_zones() else { return };
    let roles = arm_masks(zones, arm());
    bind_mask(current_thread(), roles.background, Side::Layer);
}

/// The report's line, when threads were bound since the last one.
#[cfg(feature = "diagnostics")]
fn report() {
    static SAID: Mutex<[u64; 3]> = Mutex::new([0; 3]);
    let now: [u64; 3] = std::array::from_fn(|i| BOUND_THREADS[i].load(Relaxed));
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if *said == now {
        return;
    }
    *said = now;
    tracing::debug!(
        "thread placement: bound to the better cores so far: {} title threads, {} of the layer's frame threads; \
         {} binds refused",
        now[0],
        now[1],
        now[2]
    );
}

/// `CREATE_SUSPENDED`.
const CREATE_SUSPENDED: u32 = 4;

/// A title image's new thread, bound where the title's threads run (the
/// module's text) before it runs: created suspended, bound, then let go
/// unless the title asked for it suspended.
pub extern "system" fn CreateThread(
    attributes: *const c_void,
    stack: usize,
    start: *const c_void,
    parameter: *mut c_void,
    flags: u32,
    id: *mut u32,
) -> *mut c_void {
    let create = host!("kernel32.dll", "CreateThread": extern "system" fn(*const c_void, usize, *const c_void, *mut c_void, u32, *mut u32) -> *mut c_void);
    if bound_to().is_none() {
        return create(attributes, stack, start, parameter, flags, id);
    }
    let thread = create(attributes, stack, start, parameter, flags | CREATE_SUSPENDED, id);
    if thread.is_null() {
        return thread;
    }
    bind(thread, Side::Title);
    if flags & CREATE_SUSPENDED == 0 {
        host!("kernel32.dll", "ResumeThread": extern "system" fn(*mut c_void) -> u32)(thread);
    }
    thread
}

/// A title image's mask for a thread: in [`Mode::Fast`] not passed on (the
/// module's text; the answer is the mask the thread is taken to have, the
/// better cores); in the other modes the host's call as it is.
pub extern "system" fn SetThreadAffinityMask(thread: *mut c_void, mask: usize) -> usize {
    static SAID: std::sync::Once = std::sync::Once::new();
    match bound_to() {
        Some(bound) => {
            SAID.call_once(|| {
                tracing::debug!(
                    asked = listed(mask as u64),
                    "thread placement: a title image places a thread with SetThreadAffinityMask; not passed on"
                )
            });
            bound
        }
        None => host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize)(thread, mask),
    }
}

fn host_cores() -> Result<[u64; CONSOLE_PROCESSORS], NoCores> {
    // (efficiency class, the core's processors)
    let found = classed_cores()?;
    // On a host with two kinds of core, the faster kind (the higher class).
    let fastest = found.iter().map(|core| core.0).max().ok_or(NoCores::NotTold)?;
    let mut masks: Vec<u64> = found.iter().filter(|core| core.0 == fastest && core.1 != 0).map(|core| core.1).collect();
    masks.sort_unstable_by_key(|mask| mask.trailing_zeros());
    if masks.len() < CONSOLE_PROCESSORS {
        return Err(NoCores::Few(masks.len()));
    }
    Ok(std::array::from_fn(|k| masks[k]))
}

/// The processors of `mask` as text: "8-12", "0-7, 13".
fn listed(mask: u64) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut n = 0;
    while n < 64 {
        if mask >> n & 1 == 0 {
            n += 1;
            continue;
        }
        let first = n;
        while n < 64 && mask >> n & 1 == 1 {
            n += 1;
        }
        out.push(if n - 1 == first { format!("{first}") } else { format!("{first}-{}", n - 1) });
    }
    out.join(", ")
}

/// What the layer does with a mask the title places a thread with, in
/// [`Mode::Title`].
enum Placed {
    /// A mask of console processors: these host processors.
    Host(u64),
    /// A mask of console processors on a host with no core for each: the
    /// thread is not placed.
    Dropped,
    /// Not console processors (no processor, or one past the console's:
    /// the title's mask of "all", which it makes from the host's own
    /// count): to the host as it is.
    AsItIs,
}

fn placed(mask: u64) -> Placed {
    if mask == 0 || mask >> CONSOLE_PROCESSORS != 0 {
        return Placed::AsItIs;
    }
    match cores() {
        Ok(cores) => Placed::Host(
            (0..CONSOLE_PROCESSORS).filter(|k| mask >> k & 1 == 1).fold(0, |host, k| host | cores[k]),
        ),
        Err(_) => Placed::Dropped,
    }
}

/// Says each mask of console processors the title places threads with once,
/// with what became of it.
fn said(mask: u64, host: Option<u64>, done: bool) {
    static SAID: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.contains(&mask) {
        return;
    }
    said.push(mask);
    match host {
        Some(host) => tracing::debug!(
            console = listed(mask),
            host = listed(host),
            accepted = done,
            "thread placement: the title places a thread on console processors; it runs on the host's"
        ),
        None => tracing::debug!(console = listed(mask), "thread placement: the title places a thread on console processors; not passed on"),
    }
}

/// The title's placement of a thread: not passed on, or translated from the
/// console's processors to the host's, by the mode (the module's text).
pub extern "system" fn SetThreadGroupAffinity(
    thread: *mut c_void,
    affinity: *const GroupAffinity,
    previous: *mut GroupAffinity,
) -> i32 {
    let set = host!("kernel32.dll", "SetThreadGroupAffinity": extern "system" fn(*mut c_void, *const GroupAffinity, *mut GroupAffinity) -> i32);
    if affinity.is_null() {
        return set(thread, affinity, previous);
    }
    // SAFETY: the title passes a `GROUP_AFFINITY`.
    let asked = unsafe { affinity.read_unaligned() };
    let placed = if mode() == Mode::Title { placed(asked.mask as u64) } else { Placed::Dropped };
    match placed {
        Placed::AsItIs => set(thread, affinity, previous),
        Placed::Host(mask) => {
            // (The group as the title has it: it reads the thread's own
            // first, and the cores are all of group 0.)
            let host = GroupAffinity { mask: mask as usize, ..asked };
            let done = set(thread, &host, previous);
            said(asked.mask as u64, Some(mask), done != 0);
            done
        }
        Placed::Dropped => {
            said(asked.mask as u64, None, true);
            if previous.is_null() {
                return 1;
            }
            // What the thread has, as the call would have told it.
            let get = host!("kernel32.dll", "GetThreadGroupAffinity": extern "system" fn(*mut c_void, *mut GroupAffinity) -> i32);
            get(thread, previous)
        }
    }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "placement",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-processtopology-*",
            "api-ms-win-core-processthreads-*",
        ],
        exports: vec![hle_export!(SetThreadGroupAffinity), hle_export!(SetThreadAffinityMask), hle_export!(CreateThread)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symmetric_dual_ccd_9950x3d2_splits_three_zones() {
        let cores: Vec<u64> = (0..16).map(|c| 0b11u64 << (c * 2)).collect();
        let caches = [(96 << 20, 0x0000_FFFFu64), (96 << 20, 0xFFFF_0000u64)];
        let z = compute_zones(0xFFFF_FFFF, &cores, &caches, true).unwrap();
        assert_eq!(z.title, 0x0000_3FFF);
        assert_eq!(z.submit, Some(0x0000_C000));
        assert_eq!(z.offload, Some(0xFFFF_0000));
    }

    #[test]
    fn asymmetric_x3d_uses_stacked_ccd0_and_offloads_ccd1() {
        let cores: Vec<u64> = (0..16).map(|c| 0b11u64 << (c * 2)).collect();
        let caches = [(96 << 20, 0x0000_FFFFu64), (32 << 20, 0xFFFF_0000u64)];
        let z = compute_zones(0xFFFF_FFFF, &cores, &caches, true).unwrap();
        assert_eq!(z.title, 0x0000_3FFF);
        assert_eq!(z.submit, Some(0x0000_C000));
        assert_eq!(z.offload, Some(0xFFFF_0000));
    }

    #[test]
    fn single_ccd_eight_core_leaves_unbound() {
        let cores: Vec<u64> = (0..8).map(|c| 0b11u64 << (c * 2)).collect();
        let caches = [(96 << 20, 0x0000_FFFFu64)];
        assert!(compute_zones(0x0000_FFFF, &cores, &caches, true).is_none());
    }

    #[test]
    fn placement_arms_preserve_title_and_submit_while_shifting_roles() {
        let cores: Vec<u64> = (0..16).map(|c| 0b11u64 << (c * 2)).collect();
        let caches = [(96 << 20, 0x0000_FFFFu64), (96 << 20, 0xFFFF_0000u64)];
        let z = compute_zones(0xFFFF_FFFF, &cores, &caches, true).unwrap();
        let ccd0_all = 0x0000_FFFFu64;
        let submit_only = 0x0000_C000u64;
        let ccd1 = 0xFFFF_0000u64;

        assert_eq!(
            arm_masks(z, Arm::Current),
            RoleMasks { wide: ccd1, relay: ccd1, texture: ccd1, pacer: ccd1, background: ccd1 }
        );
        assert_eq!(
            arm_masks(z, Arm::WideCcd0),
            RoleMasks { wide: ccd0_all, relay: ccd1, texture: ccd1, pacer: ccd1, background: ccd1 }
        );
        assert_eq!(
            arm_masks(z, Arm::WideRelayCcd0),
            RoleMasks { wide: ccd0_all, relay: submit_only, texture: ccd1, pacer: ccd1, background: ccd1 }
        );
        assert_eq!(
            arm_masks(z, Arm::WideRelayTexCcd0),
            RoleMasks { wide: ccd0_all, relay: submit_only, texture: ccd0_all, pacer: ccd1, background: ccd1 }
        );
        assert_eq!(
            arm_masks(z, Arm::SingleCcd),
            RoleMasks { wide: ccd0_all, relay: submit_only, texture: ccd0_all, pacer: ccd0_all, background: ccd0_all }
        );
        assert_eq!(Arm::parse(None), Arm::WideRelayCcd0);
        assert_eq!(Arm::parse(Some("")), Arm::WideRelayCcd0);
        assert_eq!(Arm::parse(Some("current")), Arm::Current);
    }
}
