# CNF (`larp`) Diff & Custom Additions Compatibility Analysis (`-gemini`)

- **Upstream CNF Repository:** `gamingwithhomie/larp` (`main` @ `0f03265a`, `2026-12-05T16:26:16Z`; Enhanced Fork = `29` commits / `79` files ahead of CNF's `stock-original` `1c2a608`).
- **Local Fork Directory:** `work\CNF-Larp-gemini`
- **Normalized Diff Summary:** `outputs\CNF-diff-summary-gemini.txt`
- **Target Hardware:** AMD Ryzen 9 `9950X3D2` (dual `96 MB` L3 CCDs) + Radeon RX 9070 XT (`16191 MB` VRAM) + `31.1 GiB` RAM, `2560x1440`, `50 FPS`, FSR 4 Quality, High preset, ported saves.

---

## 1. Architectural Diff: CNF (`larp`) vs `ReVIctory-0.60` vs `Darner v2026.12.04.01`

| Metric | CNF (`larp`) | `ReVIctory-0.60` | `Darner` |
|---|---|---|---|
| Rust files / LOC | `266` files / `205,369` lines | `372` files / `353,471` lines | `442` files / `508,298` lines |
| `host.rs` | `13,377` lines | — | `24,497` lines (`-11,120`) |
| `shadow.rs` | `4,674` lines | — | `15,269` lines (`-10,595`) |
| `descriptor/host.rs` | `3,636` lines | — | `13,883` lines (`-10,247`) |
| `resource.rs` | `3,390` lines | — | `11,909` lines (`-8,519`) |
| `watch.rs` | `1,696` lines | — | `10,060` lines (`-8,364`) |

### Why CNF Solves Unified Memory Better Than Workarounds
1. **Direct Graphics Heap Feed (`crates\larp-gpu\src\heapfeed.rs`):** Feeds `0x10340000+0xae00000` into a single GPU buffer over the async copy queue at title announcements (`WriteBack`, `Flip`, `TransientRelease`, `TransientKick`, `TransientRetired`, `Material`, `RecordPool`, `InstanceLists`), leaving card-only frame heaps `4` and `5` in VRAM without page-guard thrash or CPU diff readbacks.
2. **Hardware Tiled / Reserved Resources (`sparse.rs`):** Uses D3D12 Tier 2+ tiled resources for BVH/RTAS (`Pool::RayTracing`) and streamed geometry (`Pool::Geometry`) instead of flat full allocations.
3. **Pooled Placed Textures + Global VRAM Arbiter (`texheap.rs`, `cardmem.rs`, `hostmem.rs`):** Uses 64 MB `D3D12MemAlloc` heaps bounded per-frame (`Cache` -> `Placeable` -> `TitleDemand` -> `Required`) to evict mip cache and spill `Placeable` buffers back to PC RAM before VRAM hits DXGI overflow (preventing Darner's `12.4 GB / 13.0 GB` shared spill collapse).
4. **Native ReBAR `GPU_UPLOAD` (`host.rs`, `shadow.rs`, `memory.rs`, `descriptor/host.rs`):** Automatically places `scratch_buffer`, walk directories, descriptor shift/stride tables, and windows up to `WINDOW_MAPPED_MOST = 4096 MB` onto `D3D12_HEAP_TYPE_GPU_UPLOAD`, gated by `cardmem::may_place`.
5. **Disk-Backed PSO Release (`pipeline\make.rs`):** Writes compiled pipelines to disk blobs and frees unasked PSOs from RAM (`~11.7 GB` RAM saved per FAQ), with opt-in `LARP_PIPELINE_WAIT_MS` and automatic `LARP_AMD_GLASS_PREPASS` skip (`cad3ecfdcdcf2a7d` on `is_amd()`).
6. **Shader Translator & RX 9070 XT Fixes:** PR `#24` ported Darner's `first_thread_init` & empty-EXEC loop stall guard for water surface mosaic tiles (`larp-shader\src\emit\lower.rs`), `ffx.rs`/`fsr.rs`/`fsrfg.rs` support FSR 4 + FSR 4 FG (`2.4.0`), and `shaders\replace\` compiles custom HLSL fixes via `dxc.exe` (`85` `.dxil` replacements).

---

## 2. Custom Additions Compatibility Matrix

| Custom Addition (`ReVIctory-0.60` / `Darner`) | Status in CNF | Action Taken in `CNF-Larp-gemini` |
|---|---|---|
| **1. `9950X3D2` Dual-96 MB CCD isolation** (`cores.rs`) | **Compatible & Expanded.** CNF's `placement.rs::better()` unioned both equal `96 MB` L3 CCDs (`0xFFFF_FFFF == allowed`), causing `chosen()` to fall back to unbound across both CCDs. | **Ported + Improved** in `crates\larp-hle\src\modules\placement.rs`: `better_from_caches()` binds title + `larp-gpu` frame threads to `CCD0` (`0x0000_FFFF`, `16 >= 14` logical CPUs), while `background_to()` / `on_background_thread()` isolate `larp-pipelines-*`, `larp-pipeline-blobs`, and `dstorage` workers onto `CCD1` (`0xFFFF_0000`). |
| **1b. Process priority (`ABOVE_NORMAL_PRIORITY_CLASS`)** (`Darner` `runtime.rs`) | **Missing in CNF.** `Darner` sets `ABOVE_NORMAL_PRIORITY_CLASS`, whereas CNF only called `timeBeginPeriod(1)`. | **Cherry-picked** into `crates\larp-hle\src\runtime.rs::use_console_timers()` for steadier Windows 11 50 FPS frame pacing. |
| **2. `VICTORY_START_HIGH=1` + `Game Init` guard** (`title_settings.rs`) | **Superseded natively.** CNF hooks `frame_settings_mgr_apply` directly (`larp-hle\src\settings.rs::applying`) before first use, removing the boot race without `UPDATE_CALLS` polling. All quality fields exist under `[untested]` in `settings.ini`. | Pre-seeded `[untested]` High preset values into `data\7952987A\settings.ini` inside `Start-CNF-RX9070XT-gemini.ps1`. |
| **3. `+$100K` (`AddCash`) story wallet reward** (`title_cheats.rs`) | **Incompatible / Out of scope.** CNF removed `title_cheats.rs`, `egui`, and HLE RPC cheat dispatch; cheats use `mods\` (`.asi`/`.dll`) and `LARP_TRAINER=1`. | Not ported (left cleanly to `mods\` if needed). |
| **4. Descriptor table first-write grace deadline** (`descriptor\host.rs` `TextureQueue::written`) | **Not needed (Bug eliminated).** CNF removed `TextureQueue` and async `due` grace timers, replacing them with `descriptor\stage.rs` synchronous slot mirroring. | Not ported. |
| **5. Telemetry (`builder_enabled`, `HitchLog`, `frame_rate` `45`/`50` FPS)** | **Telemetry superseded; FPS options compatible.** CNF replaces `egui` with custom `overlay\perf.rs` (`F9`: 1%/0.1% lows, >1.5x median hitch graph, VRAM pools, GPU busy) and `pipeline::take_drops()`. `LARP_FRAME_RATE=50` works via env, though `settings.rs` menu only listed `30/40/60`. | Added `45` and `50` to `frame_rate` choices in `crates\larp-game\src\settings.rs` for `options.ini`/`settings.ini` & `F10` menu; `LARP_FRAME_RATE=50` configured in launcher. |
| **6. ReBAR / Memory Tuning / `fileback` / `ramtrim` / `rangelock`** | **Superseded natively.** CNF's `heapfeed.rs`, `sparse.rs`, `texheap.rs`, `cardmem.rs`, and `WINDOW_MAPPED_MOST=4096 MB` natively achieve ~10 GB RAM without Darner commit workarounds or manual `VICTORY_WINDOWS_BAR_MB` tuning. | Configured `LARP_RESOLUTION=2560x1440`, `LARP_UPSCALER=fsr`, `LARP_UPSCALER_SCALE=quality`, `LARP_PIPELINE_WAIT_MS=8`, `LARP_PRELOAD_THREADS=12`, `LARP_DSTORAGE_WORKERS=8`, `LARP_DSTORAGE_STAGING_MB=64`, `--console series-x`. |
| **7. Save Migration (`%LOCALAPPDATA%\ReVIctory\data\7952987A`)** | **100% Compatible (`saves\` + `storage\` only).** Per CNF docs, never copy `settings.ini` or `temp\`. | Auto-seeded into `work\CNF-Larp-home-gemini\data\7952987A`. |

---

## 3. Build & Verification (`x86_64-pc-windows-gnullvm`)

- Also fixed GNU/MinGW cross-toolchain compatibility: `crates\larp-gpu\build.rs` links `uuid` (`IID_IUnknown` in `D3D12MemAlloc.o`) under `gnu`, and `target\agility-gemini.def` exports `D3D12SDKPath` and `D3D12SDKVersion` in `larp-gemini.exe` (`llvm-objdump -p` verified).
- **Unit Tests (`--offline --locked --lib`):**
  - `larp-core`: `7 passed; 0 failed`
  - `larp-formats`: `35 passed; 0 failed; 4 ignored` (benchmarks / external fixtures)
  - `larp-game`: `60 passed; 0 failed`
  - `larp-gpu`: `3 passed; 0 failed; 1 ignored` (`compare_listed_shader_resolution`)
  - `larp-hle`: `50 passed; 0 failed; 3 ignored` (includes `3` new `modules::placement::tests::*`)
  - `larp-loader`: `0 passed; 0 failed`
- **Release Binary:** `outputs\CNF-RX9070XT-gemini\bin\larp-gemini.exe` (`84,666,368` bytes, SHA-256 `DB47864EDFCA5E8DF0FB4BD7E322A3EAA66333C3DA1D4126D4179911D5004D5C`), `154` `shader-replace` files (`85` `.dxil`), Agility SDK `620` (`D3D12Core.dll`), FidelityFX `2.4.0` (`amd_fidelityfx_*.dll`).
