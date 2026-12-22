# Performance

Rustyard should feel instantaneous and cost nothing while idle. These are the targets and how each is measured. Correctness and security come first: no target justifies skipping verification.

| Metric | Target | How it is measured |
|---|---|---|
| Release binary size | < 30 MiB | CI `Benchmark` step fails above the budget (Linux x86-64 and ARM) |
| CLI cold start (`rustyard search grep`) | < 150 ms | CI `Benchmark` step: mean of 20 runs |
| GUI first frame | < 500 ms | Manual: time from launch to window content |
| GUI scrolling | Smooth at the display's refresh rate | Manual: scroll the full Discover list |
| GUI idle memory | < 80 MiB with the software renderer; GPU renderer reported, not budgeted | Manual: Task Manager / `ps` after start, Discover page |
| Idle CPU | ~0% | No timers or polling; iced redraws only on input or completed work |
| Network on start | 1 conditional request | `If-None-Match` on the registry index; a 304 when unchanged |
| Search | < 5 ms over the full registry | In-memory scan of every entry, 0.2 to 1.1 ms over 608 apps on an Apple M3 Max (2026-12-21, below); no index structure needed at this size |

## Why these choices

- **GPU rendering (wgpu) with a software fallback (tiny-skia).** The first builds drew everything on the CPU. That was light (about 40 MB) but scrolling the catalogue visibly stuttered on high-DPI screens, which is worse than the memory it saved. The GPU renderer scrolls smoothly; the price is graphics-driver memory and a larger binary. Machines without a usable GPU fall back to tiny-skia automatically, and `ICED_BACKEND=tiny-skia` forces it.
- **Compact JSON index** downloaded once instead of GitHub API calls per application: one request, works offline, no rate limits.
- **Registry snapshot in the binary**: the first start shows the full catalogue without waiting for the network.
- **Logos are shrunk once and cached** as 96 px PNGs, so later starts decode only tiny images and work offline.
- **No database**: a few hundred entries fit in memory; receipts are one small TOML file each.
- **No async runtime of our own**: work runs on short-lived threads that exit when done.
- **Release profile**: `opt-level = "z"`, fat LTO, one codegen unit, `panic = "abort"`, stripped symbols, with `opt-level = 3` for the crates that hash, decompress and decode (sha2, zlib-rs, lzma-rust2, crc32fast, simd-adler32, image, png, fdeflate, zune-jpeg, serde_json) and, since 2026-12-21, for rustyard-core, which searches and reads the index. `"z"` alone saved 1.0 MB but made SHA-256 1.5x and logo decoding 1.8-3.6x slower; the overrides keep most of the saving and make those paths faster than before. That left rustyard-core itself slower: a search took about 0.4 ms longer and parsing the index about 1.5 ms, which its own override now makes up for (next table). Measured on Windows 11 (Ryzen AI 9 465, loaded machine) on 2026-12-18 with a throwaway benchmark at high priority, the four builds interleaved; min / median of 9 runs in ms unless noted:

  | | `"s"` (before) | `"z"` | **`"z"` + overrides** | `"s"` + overrides |
  |---|---|---|---|---|
  | `rustyard.exe` | 10.28 MB | 9.24 MB | **9.35 MB** | 10.41 MB |
  | SHA-256 of 200 MB | 240 / 257 | 349 / 420 | **191 / 208** | 184 / 227 |
  | Extract typst 0.15.1 `.tar.xz` (17 MB) | 1320 / 1831 | 1456 / 1870 | **1452 / 1699** | 1341 / 1807 |
  | Extract typst 0.15.1 `.zip` (22 MB) | 456 / 531 | 464 / 603 | **394 / 520** | 452 / 621 |
  | Parse `registry/index.json` | 5.3 / 6.4 | 6.6 / 7.3 | **6.8 / 7.1** | 6.0 / 7.1 |
  | One search | 2.4 / 2.6 | 2.8 / 3.0 | **2.8 / 3.2** | 2.6 / 2.7 |
  | Decode a 512 px PNG logo and shrink it to 96 px | 9.0 / 10.4 | 16.0 / 17.1 | **8.4 / 9.2** | 8.4 / 8.9 |
  | The same for a JPEG | 5.6 / 6.9 | 20.3 / 21.4 | **4.6 / 5.7** | 4.6 / 5.0 |
  | `rustyard search grep`, 15 runs | 59 / 95 | 69 / 92 | **77 / 98** | 70 / 94 |
  | GUI window visible, fresh `RUSTYARD_HOME`, 8 runs | 435 / 824 | 481 / 665 | **462 / 758** | 522 / 827 |

  The last two rows show no difference beyond the machine's noise (a second run of 30, `"s"` against the chosen profile: 92 / 124 and 95 / 129 ms). iced creates its window hidden and shows it once the wgpu device and shaders are ready, so the GUI row includes naga's shader translation. With fat LTO, per-crate levels still count: whole-program optimization runs at the root crate's level, but functions keep their own crate's size attributes. Generic code is compiled where it is used, so the `serde_json` override does not reach the index's `Deserialize` code in rustyard-core; rustyard-core's own override does.

  rustyard-core at `"z"` and at 3, before and after search stopped copying words that need no copy. Measured on an Apple M3 Max on 2026-12-21 with the published index (608 apps, 2.5 MB). The machine was busy with other builds, so the first rows are CPU time of the thread, not elapsed time, with a throwaway benchmark; lowest / lowest median of 3 interleaved runs in ms:

  | | `"z"`, old search (before) | 3, old search | `"z"`, new search | **3, new search** |
  |---|---|---|---|---|
  | Search `grep` | 2.38 / 2.55 | 1.10 / 1.15 | 0.54 / 0.58 | **0.25 / 0.28** |
  | Search `terminal with gpu rendering` | 5.65 / 5.99 | 2.52 / 2.65 | 2.61 / 2.76 | **1.12 / 1.18** |
  | Search `open source vs code alternative` | 4.70 / 5.05 | 2.21 / 2.42 | 1.75 / 1.84 | **0.77 / 0.84** |
  | Search `elastisearch` (misspelled) | 3.11 / 3.34 | 1.42 / 1.49 | 0.99 / 1.03 | **0.46 / 0.48** |
  | Parse and check the index | 7.32 / 7.76 | 3.92 / 4.29 | 7.09 / 7.57 | **3.91 / 4.36** |
  | `rustyard search grep`, elapsed, min / median of 60 runs | 20.8 / 22.7 | | | **12.4 / 14.1** |
  | `rustyard` (arm64) | 8.90 MB | | | **9.67 MB** |

- **The website's WebAssembly has its own profile** (`site` in `Cargo.toml`): the release profile with rustyard-core back at `"z"`, because every visitor downloads it. With rustyard-core at 3 the front page's file grows from 567 to 638 kB, or 182 to 219 kB gzipped (2026-12-21).

## Measured on Windows 11 x86-64 (2026-12-14)

| Metric | Result |
|---|---|
| Release binary (`rustyard.exe`, GUI + CLI) | 9.4 MiB (5.8 MiB with the software renderer only) |
| CLI `rustyard search grep`, mean of 20 runs | 51 ms |
| GUI: window created after launch | 26 ms (first frame not separately instrumented) |
| GUI private memory, idle on Discover, GPU renderer | 206 MB (DirectX 12), 233 MB (Vulkan); mostly graphics-driver allocations |
| GUI working set, idle on Discover, software renderer | 40.8 MB |
| GUI CPU time over 5 s idle | 0 ms |

Results for macOS and Linux come from the CI `Benchmark` step logs; nobody has measured the GUI numbers by hand on those systems yet.

## Window resizing (Windows)

wgpu tries Vulkan first on Windows. On the development machine every Vulkan swapchain resize stalled about 2 s: 60 scripted resize steps took 60 to 120 s, and the first scroll after start could freeze the same way. DX12 did the same 60 steps in about 3.5 s (worst step about 150 ms) with similar CPU time. Rustyard therefore uses DX12 on Windows and builds only that backend there: Vulkan and OpenGL are left out, which makes `rustyard.exe` about 0.8 MB smaller and spares every start loading `opengl32.dll`. Setting `WGPU_BACKEND` to anything else gives software rendering. `mailbox` presentation is not used: some GPUs do not offer it and wgpu aborts.
