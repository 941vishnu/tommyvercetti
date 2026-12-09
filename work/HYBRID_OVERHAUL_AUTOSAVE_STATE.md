# CNF-Larp-gemini Hybrid Native-PC Overhaul — Cross-Account Autosave & Resume Ledger

**Last Updated:** 2026-12-09T12:22:30+05:30  
**Current Milestone:** `M2 IN_PROGRESS` (`M0` & `M1` DONE — M1 verified green & backed up to `D:\CNF-build-target-gemini\checkpoints\M1\`)  
**Approach:** Hybrid Data-Oriented Zero-Lock Rust (`rustc 1.98.1-gnullvm`, `target-cpu=znver5`, `std::arch::x86_64` AVX-512/BMI2, inline TEB x86-64 asm) + C++ FFI (`clang++ -O3 -march=znver5 -DNDEBUG`).

---

## Quick-Resume Instructions (For Any New Session / Secondary Account on Gemini Hydrogen)

If the primary account hit its weekly usage limit and you are resuming from a new session/account:
1. **Read this file** and `C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases\work\HYBRID_OVERHAUL_CHECKPOINT.json`.
2. **Audit Reference (Mirrored in Workspace):**
   - Full report: `C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases\work\audit-v18-mirror\native_pc_line_by_line_audit_v18.md`
   - Master verified roadmap JSON: `C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases\work\audit-v18-mirror\audit_shards\PRINCIPAL_ROADMAP.json`
   - Domain syntheses: `ARCH_GPU.json`, `ARCH_CPU_SHADER_IO.json`, `ARCH_NATIVE_PC.json` in the same folder.
3. **Hard Invariants (NEVER VIOLATE):**
   - **NEVER edit `apps\larp\build.rs`** (`SHA-256 = 37706FED0646FFE2CEC1CA3A13FFB2FF387B194967C72843C6C56F99E8A39503`).
   - **Keep `D:\CNF-cache-gemini` (`84,072+` pre-warmed PSOs) 100% valid by default:** All DXIL-changing improvements in `crates\larp-shader` (`M7 / RW-5`) MUST be gated behind opt-in `LARP_RDNA4_DXIL=1` (off by default).
   - **NEVER enable `LARP_STRICT_SRV_LAYOUT=1` by default** and **NEVER remove global/scratch UAV sync after `BuildRaytracingAccelerationStructure` in `rt.rs:3410-3424`** (`0x887A0006` TDR hazards).
   - **Offline Build & Test Toolchain (Windows PowerShell 5.1 — no `&&`/`||`, redirect `cargo` `*> $log`):**
     ```powershell
     $ws = 'C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases'
     $env:RUSTUP_HOME = "$ws\work\revictory-rust\rustup"
     $env:CARGO_HOME  = "$ws\work\revictory-rust\cargo"
     $llvm = "$ws\work\revictory-rust\llvm-mingw-20261202-ucrt-x86_64\bin"
     $env:PATH = "$llvm;$ws\work\revictory-rust\rustup\toolchains\1.98.1-x86_64-pc-windows-gnullvm\bin;$env:PATH"
     $env:CC  = 'clang'; $env:CXX = 'clang++'; $env:AR = 'llvm-ar'
     $env:DXC = "$ws\work\CNF-sdk-gpt\microsoft.direct3d.dxc\build\native\bin\x64\dxc.exe"
     $env:CARGO_TARGET_DIR = 'D:\CNF-build-target-gemini'
     $env:RUSTFLAGS = $null
     Set-Location "$ws\work\CNF-Larp-gemini"
     # Test:
     cargo test --offline --locked --workspace -j 8 *> D:\CNF-build-target-gemini\overhaul-test.log
     # Release Binary (passes agility-gemini.def ONLY to final larp link):
     $defArg = "link-arg=$ws\work\CNF-Larp-gemini\target\agility-gemini.def"
     cargo rustc --offline --locked --release -p larp --bin larp -j 8 -- -C $defArg *> D:\CNF-build-target-gemini\overhaul-build.log
     ```
   - **Dual Runtime Deployment (Always Mirror Identically):**
     - `$ws\outputs\CNF-RX9070XT-gemini\bin\larp-gemini.exe` & `$ws\outputs\Start-CNF-RX9070XT-gemini.ps1`
     - `C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\outputs\CNF-RX9070XT-gemini\bin\larp-gemini.exe` & `...\Start-CNF-RX9070XT-gemini.ps1`
   - **After Every Milestone:** Run `powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$ws\work\Save-OverhaulCheckpoint.ps1" -Milestone "M<N>" -Status "DONE" -Notes "..."` so checkpoints stay current on disk.

---

## Milestone Checklist

- [x] **M0 — Cross-Account Autosave Setup & v18 Baseline Snapshot** (`D:\CNF-build-target-gemini\checkpoints\M0-v18-baseline\`)
- [x] **M1 — Native PC Input, "0 or 100" LT/RT Trigger Fix, SDL3 Coexistence, Raw 1:1 Mouse/Driving & 8 Runtime Crash/Save/Audio Safety Fixes** (`Tier-1 #1, #13, #14 + RW-4 Input Core`) — **DONE & AUTOSAVED** (`251 passed; 0 failed`)
- [ ] **M2 — High-Res Waitable Timer Frame Pacing (`58.5 FPS` Ceiling Fix), Waitable SwapChain, VRR/Uncapped Modes, AMD Anti-Lag 2, 4-Slot FrameGen Ring, HDR10 PQ Pipeline, Ultrawide `SPLIT=4`, Native AA & AMD DRED 1.2** (`Tier-1 #2, #10, #11, #14 GPU`)
- [ ] **M3 — 9950X3D2 Dual-CCD Submit Core Isolation (`14-15`), C++ `D3D12MA` `-DNDEBUG -march=znver5`, Release `CardClock`/String-Lock Stripping, 53,246 In-Place TEB `gs:[disp32]` TLS Patch & 1024-Stripe Lock-Free Subrender Sync** (`Tier-1 #3, #4, #8, #9`)
- [ ] **M4 — Data-Oriented `draw.rs`/`list.rs`/`shadow.rs`/`host.rs` Zero-Lock Hot Path (`with_state`, Cached PSO, SIMD 32B Descriptor Diffing, `card_constants_at` Write-Epoch Direct Bind, 32-Slot TLS `Kept` Cache, `InAirSnapshot`, Flat V-Cache `watch::Journal` & `card_before` Coalescing)** (`Tier-1 #5, #6, #7 + RW-2`)
- [ ] **M5 — 16 GiB VRAM Residency (`2.4 GiB` Kept Mips), Zero-Lift Windows 11 `xmem` Slab, Batch DirectStorage + `<10 us` `WaitOnAddress` & `znver5` SIMD BCPack / Zero-Alloc Texture Codec** (`Tier-1 #12 + RW-3`)
- [ ] **M6 — Unified Prelude Submission, Resource-Scoped Buffer Barriers, Lock-Free 2M `HostHeap` Bitset/Reclamation, Contiguous 2 GiB Lock-Free APU Audio (`znver5` SIMD XMA2 + Stereo Reverb + WASAPI Fallback) & Async `XTaskQueue` Saves** (`RW-1 + RW-6`)
- [ ] **M7 — 3x Faster Shader Translator Pipeline (`by_hash` FSSM Filter + Hoisted Analyses) & Opt-In RDNA 4 Native SM 6.6 DXIL Codegen (`LARP_RDNA4_DXIL=1`: Native `half2`, Zero `UMin` Clamp, NGG, Wave64 `RayQuery`, GFX10 ISA Fixes)** (`RW-5`)
- [ ] **M8 — Final Release Build, Dual Mirror Deployment, Live 3D Gameplay Benchmark & 44-Check QA Gate Verification**
