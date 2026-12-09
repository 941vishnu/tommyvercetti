# KT Transfer — `CNF-Larp-gemini` (GTA 6 Recomp / `larp`) for RX 9070 XT + Ryzen 9 9950X3D2

**Handoff Timestamp:** `2026-12-06T00:39+05:30`  
**Active Task Status:** Game boots stably into open-world gameplay at `~48–52 FPS`, `~9.2–10.3 GB` RAM, saves ported (`$18,523` / `$20,000`), and caches warmed (`80,204` pipeline files, `21,402` shader files). **Remaining Blocker:** In-game diffuse/indirect lighting is missing (surfaces/character silhouette pitch dark while local lamp, fireplace, volumetric sunbeams, and HUD render). **Diagnostic & Wave32 override code edits have just been written to source and are waiting to be tested/compiled** (previous `cargo` command was canceled before running, and a live `larp-gemini.exe` `PID 5920` was running on desktop at `00:37:20`).

---

## 1. Environment, Paths & Constraints

### Hardware & Target Profile
- **CPU:** AMD Ryzen 9 `9950X3D2` (dual `96 MB` L3 CCDs: `CCD0` = logical CPUs `0–15` / mask `0x0000_FFFF`, `CCD1` = `16–31` / mask `0xFFFF_0000`)
- **GPU:** AMD Radeon RX 9070 XT (`16191 MB` VRAM, `13055 MB` DXGI budget, `WaveLaneCountMin = 32`, `WaveLaneCountMax = 64`, RT Tier `1.1`, Tiled Tier `4`)
- **RAM:** `31.1 GiB`
- **Target:** `2560x1440`, `50 FPS`, FSR 4 Quality (`scale = 0.667`, FidelityFX `2.4.0`), Frame Gen `off`, borderless fullscreen, ported story saves.

### Key Directories & Reference Trees
- **Workspace Root:** `C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases`
- **Our `-gemini` Fork (`gamingwithhomie/larp` @ `0f03265a`):** `work\CNF-Larp-gemini` (`266` `.rs` files / `205,426` lines)
- **Upstream Baseline Reference Trees:**
  - `work\CNF-Larp-gpt` (`1c2a608` CNF baseline)
  - `work\ReVIctory-0.60` (`372` `.rs` files)
  - `work\Darner` (`v2026.12.04.01`, `442` `.rs` files)
- **Game Directory:** `C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\Game\game_scarlett_master.exe`
- **User Saves Source:** `C:\Users\user\AppData\Local\ReVIctory\data\7952987A` (`saves\` + `storage\` only; never copy `settings.ini` or `temp\`)
- **Runtime Home (`-gemini`):** `work\CNF-Larp-home-gemini\` (`data\7952987A`, `cache\pipelines`, `cache\shaders`, `logs\`)
- **Outputs Staging:** `outputs\` AND mirror `C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\outputs\`
- **Blocked / Missing Tools:** `git.exe` and `python` are NOT installed. Use PowerShell + `cargo` + `curl.exe` + `tar.exe`.

### Hard Constraints (MUST FOLLOW)
1. **PERMISSION BLOCK:** The user **DENIED** editing `work\CNF-Larp-gemini\apps\larp\build.rs`. **NEVER attempt to modify `apps\larp\build.rs`.**
2. **Naming & Sync:** Keep `-gemini` in all custom output filenames/scripts (`CNF-*-gemini*`, `Start-CNF-RX9070XT-gemini.ps1`, `Play-CNF-50fps*-gemini.cmd`, `CNF-RX9070XT-gemini\`), and always sync updated outputs from `$ws\outputs\` to `C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\outputs\`.
3. **Process Lock Check:** Check `Get-Process larp*` before copying over `outputs\CNF-RX9070XT-gemini\bin\larp-gemini.exe` (`PID 5920` was active at `12/6/2026 12:37:20 AM`).

---

## 2. Offline Rust Toolchain & Exact Build Command

Because `apps\larp\build.rs` uses MSVC `/EXPORT:...` flags rejected by `lld-link` under `x86_64-pc-windows-gnullvm`, build using `cargo rustc` + `target\agility-gemini.def` (which exports `D3D12SDKVersion DATA` and `D3D12SDKPath DATA`):

```powershell
$ws = 'C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases'
$env:RUSTUP_HOME = "$ws\work\revictory-rust\rustup"
$env:CARGO_HOME  = "$ws\work\revictory-rust\cargo"
$llvm = "$ws\work\revictory-rust\llvm-mingw-20261202-ucrt-x86_64\bin"
$env:PATH = "$llvm;$ws\work\revictory-rust\rustup\toolchains\1.98.1-x86_64-pc-windows-gnullvm\bin;$env:PATH"
$env:CC   = 'clang'
$env:CXX  = 'clang++'
$env:AR   = 'llvm-ar'
$env:DXC  = "$ws\work\CNF-sdk-gpt\microsoft.direct3d.dxc\build\native\bin\x64\dxc.exe"
Set-Location "$ws\work\CNF-Larp-gemini"

cargo +1.98.1-x86_64-pc-windows-gnullvm test --offline --locked --lib -p larp-gpu --no-fail-fast
cargo +1.98.1-x86_64-pc-windows-gnullvm rustc --offline --locked --release -j 6 -p larp --bin larp -- -C "link-arg=$ws\work\CNF-Larp-gemini\target\agility-gemini.def"
```

Runtime DLL dependencies already staged in `outputs\CNF-RX9070XT-gemini\bin\`:
- `larp-gemini.exe` (currently `84,666,368` bytes from `2026-12-05 23:41:49`, does NOT include the new unbuilt edits below)
- `libc++.dll`, `libunwind.dll` (from `$llvm`)
- `D3D12\D3D12Core.dll` (Agility SDK `620`)
- `fsr\amd_fidelityfx_*.dll` (`2.4.0` / `4.1.2`)
- `shader-replace\*` (`85` `.dxil`, `64` `.views`, `5` `.interface`)

---

## 3. Code Changes Already Built vs Pending Unbuilt Edits

### A. Ported & Verified in Current Staged Binary (`23:41:49`)
1. **Dual-96 MB CCD Split (`crates\larp-hle\src\modules\placement.rs`):**
   - `better_from_caches()` (L184, L224): CNF upstream's `better()` unioned both equal `96 MB` CCDs (`0xFFFF_FFFF`), causing `chosen()` to fall back to unbound. Fixed so title + `larp-gpu` frame threads bind strictly to `CCD0` (`0x0000_FFFF`, `16` threads).
   - `background_to()` / `background_thread()` (L261–379): Isolates heavy background workers (`larp-pipelines-*`, `larp-pipeline-blobs`, `dstorage` workers) onto `CCD1` (`0xFFFF_0000`). Wired through `crates\larp-gpu\src\host.rs` (`on_background_thread`, L1331–1340), `lib.rs` (L126), `pipeline\make.rs` (L1251), `pipeline\blobs.rs` (L594), and `crates\larp-hle\src\modules\dstorage.rs` (L461).
   - Verified in live log (`larp-gemini-20261206-002101.log`): `bound="0-15", workers="16-31"`; unit tests in `larp-hle`: `50 passed; 0 failed; 3 ignored`.
2. **Process Priority (`crates\larp-hle\src\runtime.rs`):**
   - Cherry-picked `SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS)` (L193, L204) from `Darner`.
3. **FPS Menu Options (`crates\larp-game\src\settings.rs`):**
   - Added `"45"` and `"50"` to `frame_rate` choices (L252). Unit tests: `60 passed; 0 failed`.
4. **GNU Link Fix (`crates\larp-gpu\build.rs`):**
   - Linked `uuid` under `gnu` (L18) for `D3D12MemAlloc.o`.
5. **Launcher & Docs:**
   - `outputs\Start-CNF-RX9070XT-gemini.ps1` (resolves `0x887A0006` first-entry AMD TDR from `000935.log` via `LARP_ONE_QUEUE=1`, `--card-budget 11500 --stream-budget 3500`, `LARP_PIPELINE_WAIT_MS=4`, clean UTF-8 no-BOM `[picture]` `settings.ini`, `LARP_UPSCALER_SCALE=0.667`).
   - `outputs\Play-CNF-50fps-gemini.cmd`, `outputs\Play-CNF-50fps-SeriesS-gemini.cmd`
   - `outputs\CNF-diff-summary-gemini.txt`, `outputs\CNF-compatibility-gemini.md`

### B. Unbuilt Edits Currently in Working Source Tree (NOT YET COMPILED!)
These 4 files were edited right before handoff to diagnose & test the lighting bug and MUST be tested/compiled next:
1. **`crates\larp-gpu\src\host.rs` (L1482–1496):** Honors optional `LARP_HOST_MAX_WAVE` env var (matching `apps\larp\src\translate.rs:182`), clamped to `[o1.WaveLaneCountMin, o1.WaveLaneCountMax]`, logging `min`, `max`, and `effective` wave lanes before calling `larp_shader::emit::set_host_max_wave(effective)`.
2. **`crates\larp-gpu\src\pipeline\make.rs` (L279):** Removed `#[cfg(feature = "diagnostics")]` from `pub(crate) fn missing(p: &Pending) -> Option<String>`.
3. **`crates\larp-gpu\src\pipeline.rs` (L547, L604–621, L778):** Added `dropped_logged: AtomicBool` at the end of `Pipeline` (keeping `offset_of!(Pipeline, packet) == 0x10` intact) and `pub(crate) fn log_missing_once(this: This, op: &str)` to emit one `WARN` per unique dropped pipeline with `why` + exact `shaders` list.
4. **`crates\larp-gpu\src\draw.rs` (L2708, L3821, L6257):** Calls `crate::pipeline::log_missing_once(...)` in `prepare_for` (`"draw"` / `"mesh"`), `dispatch`, and `execute_indirect` when `host_pipeline` returns `None`.

---

## 4. Deep Root-Cause Findings for "No Lighting At All"

### Observed Symptoms (`media_1796496800923_8e358f70.jpg` + `larp-gemini-20261206-002101.log`)
- **What renders:** HUD/minimap/cash, bright window volumetric sunbeams, fireplace glow, local lamp light on right pillar/chair/upper-left wall.
- **What is missing:** Virtually all indirect/diffuse GI / ambient room & character lighting (Jason silhouette, floor, room walls outside local lamp are pitch dark).
- **Log Facts (`002101.log`):**
  - Performance is smooth (`~48–52 FPS`, `0.0 ms` copies, `~10,266 draws/frame`), **but reports `dropped per frame: 14 without a host pipeline (0 being made)`**.
  - **4 compute shaders failed to translate** (`18:51:03–04`):
    1. `b22a16a178976e1b` (`error=converter shader.dxil v2: GFX10 code at 0x22c: a wave sum of 16-bit floats where not every lane runs is not supported`)
    2. `a26a38d61f256901` (`error=converter shader.dxil v2: GFX10 code at 0x360: a wave sum of 16-bit floats where not every lane runs is not supported`)
    3. `6871d6e4b3ac9a10` (`CS_TransmissionVolumetrics`, `a lane mask holding lanes elsewhere read as data is not supported` -> replacement `.dxil` skipped because it has no `.interface` file!)
    4. `926c46bab3b86bd6` (`CS_TransmissionVolumetricsSubmerged`, same error -> replacement `.dxil` skipped because it has no `.interface` file!)
  - `83` of `85` `.dxil` replacements applied (`shader replaced count: 83`; only `6871d6e4` and `926c46ba` failed to apply).
  - Other runtime warnings: `queues: a wait for a memory value was not met at a present`, `unordered buffer view: the host would refuse it, left null`, `indirect execution: dropped` (`stride=12`, `stride=20`, `stride=16`), `ERROR larp_gpu::regions: memory the GPU owns`.

### Why Wave64 vs Wave32 on RX 9070 XT Is Suspect #1
1. On RX 9070 XT, DX12 reports `WaveLaneCountMin = 32, WaveLaneCountMax = 64`. Because `host.rs` passed `o1.WaveLaneCountMax` (`64`), `larp_shader::emit::host_uses_wave32()` returned **`false`**.
2. **CRITICAL GATING IN CNF (`larp-shader`):**
   - `crates\larp-shader\src\emit\mod.rs:574`: ALL compute retry/lowering fallbacks (`without_early_outs`, `without_skips`, `deep`, `local_waves`, `widen`) are gated on **`&& host_uses_wave32()`**!
   - `crates\larp-shader\src\emit\by_hash.rs:66`: All `!r.every_host` entries in `by_hash::CODE` and `by_hash::WHOLE` (`Rule::LanePairs`, `Rule::WaveWide`, e.g., `CS_ShadowRenderTiled*`, `CS_GenerateShadowMasks_HairOnly`) are gated on `host_uses_wave32()`.
   - **Every single one of the 85 replacement shaders (`shaders\replace\*.hlsl`)** — including `ScreenProbes_*`, `IrradianceCache_*`, `DeferredGather_*`, `CS_Gather_Classified_4_*`, `RTShadowTrace*` — is explicitly compiled with **`[WaveSize(32)]`**.
   - `crates\larp-shader\src\emit\container.rs:194`: Shaders with `s.wave_size == None` emit WaveSize range `(0, u32::MAX)`, allowing `amdxc64` to choose Wave32 even when `larp-shader` assumed `host_uses_wave32() == false` (Wave64).
3. **`Darner` Comparison (`half_sum` & `WaveActiveSum`):**
   - `work\Darner\crates\darner-shader\src\emit\wave.rs:1341` identifies the 16-bit float `WaveActiveSum` pattern as `compute_graph_ops:CS_TransposeVecMatMulAlignedOperation` (used by R* neural/compute-graph passes!).
   - `Darner` (`emit\lower.rs:2634`) had `if !every && halves { return Err(WHERE); }` (allowing Wave64 hosts to proceed when `halves == false`), whereas `CNF` (`emit\lower.rs:3365`) rejects `!every` on Wave64 as well without retrying `without_early_outs`/`widen` (unless `host_uses_wave32()` is `true`!).
   - `Darner` (`emit\mod.rs:835–900`) also explicitly added a `LOOPS_OFF` retry so `926c46bab3b86bd6` (`CS_TransmissionVolumetricsSubmerged`) would translate instead of dropping!

### Secondary Hypotheses (Verify If Wave32 Alone Doesn't Restore All Lighting)
- **What are the `14 without a host pipeline`?** With the new `log_missing_once` edit built, the next run's log will immediately list every missing shader hash. (Check if any graphics/compute lighting PSO failed beyond the 4 untranslated shaders.)
- **`LARP_ONE_QUEUE=1` vs `MultiQueue` (`0`):** `Start-CNF-RX9070XT-gemini.ps1` already exposes `-MultiQueue`. Once `host_max_wave = 32` is tested, verify whether `LARP_ONE_QUEUE=1` has any visual side effect vs `0` (`-MultiQueue`). Note: `play-20261205-233837-gpt.log` (`1c2a608` with `ONE_QUEUE=0`) had `7` `queues: a wait for a memory value was not met` warnings too, and `000935.log` (`ONE_QUEUE=0`) TDR'd 3 s after open-world entry.
- **`[untested]` quality flags (`settings.ini`):** Currently omitted so console defaults apply (`-HighUntested` adds them). Note: `shader_cache.rs:76` hashes `host_uses_wave32()` and `pipeline\blobs.rs` keys by translated DXIL, so toggling `LARP_HOST_MAX_WAVE=32` keeps the existing Wave64 cache intact and safely builds Wave32 entries alongside it.

---

## 5. Immediate Next Steps for New Gemini Session

1. **Test & Build the Pending Edits:**
   - Run `cargo test --offline --locked --lib -p larp-gpu` and rebuild `larp.exe` with the exact `cargo rustc ... -C "link-arg=...\agility-gemini.def"` command in Section 2.
2. **Stage Updated Binary Safely:**
   - Check `Get-Process larp*`; ask/stop any old `larp-gemini.exe` (`PID 5920` or newer) before overwriting `outputs\CNF-RX9070XT-gemini\bin\larp-gemini.exe` (and sync to `C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\outputs\`).
3. **Run Diagnostics Check (Wave64 + Drop Hashes vs `LARP_HOST_MAX_WAVE=32`):**
   - **First**, test launching with `$env:LARP_HOST_MAX_WAVE = '32'` (or wire default `32` in `Start-CNF-RX9070XT-gemini.ps1` with a `-Wave64` switch): note first launch in Wave32 mode will translate shaders (~20s) + compile changed pipelines (~1–3 min once).
   - Inspect the new `work\CNF-Larp-home-gemini\logs\larp-gemini-*.log` for:
     - `host device: wave lanes min=32 max=64 effective=32`
     - Zero (or reduced) `shader: does not translate` warnings (`b22a16a178976e1b`, `a26a38d61f256901`, `6871d6e4b3ac9a10`, `926c46bab3b86bd6`)
     - Both `6871d6e4` and `926c46ba` showing `shader replaced`
     - `pipeline: dropped once, no host pipeline` lines (verifying whether `dropped per frame` drops from `14` to `0`, or revealing any remaining culprit hashes!)
4. **If Wave32 Fixes Lighting:**
   - Make `$env:LARP_HOST_MAX_WAVE = '32'` (unless `-Wave64` switch passed) persistent in `outputs\Start-CNF-RX9070XT-gemini.ps1`, sync all `-gemini` files to `C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\outputs\`, run full crate tests (`larp-core`, `larp-formats`, `larp-game`, `larp-gpu`, `larp-hle`, `larp-shader` `--lib`), and have the user confirm full lighting + `50 FPS` stability.
5. **If Wave32 Still Has Specific Translation Failures or Missing Lighting:**
   - Check the exact `pipeline: dropped once` logs + inspect `crates\larp-shader\src\emit\lower.rs:3345` (`half_sum`) / `emit\mod.rs:574` (`without_early_outs` / `without_skips` / `LOOPS_OFF` port from `Darner`), and test `-MultiQueue` (`LARP_ONE_QUEUE=0`).
