# Research: the PCs gamers have, for our hardware tiers and memory budgets

Researched 2026-12-16 for the scene-memory question raised that day: the scene limit (the voxel scene's GPU buffers, `scene_used_peak_mib`) went from 704 MiB to 4 GiB, with about 2 GiB provisional for the low end. This note checks those numbers and the low-end reference in `AGENTS.md` ("Use the whole machine") against what Steam users run. It also checks what wgpu and the drivers let one buffer hold.

Figures come from the source named next to them, for the month named. Anything worked out rather than read off a source is marked **(inferred)**.

## TL;DR

- **The low end (4 threads, 8 GB RAM with about 5 GiB free, 4 GB VRAM, no ray queries) is still the right floor.** It sits a little *below* the 10th percentile of a machine that runs modern 3D games, which is where a floor belongs:
  - VRAM: 4 GB is the 10th percentile of all Steam PCs. Among GPUs with more than 2 GB it is about the 5th; 6 GB is the 10th (November 2026).
  - RAM: 8 GB or less is 8.6% of Steam, so the 10th percentile is 12 GB.
  - Cores: 4 cores or fewer is 15% of Steam, so the 10th percentile is 4 cores.
  - The GTX 1650 (4 GB, no RT) is still the **9th most common GPU on Steam (2.41%)** and the most common GPU without RT.
  - Hytale's and Enshrouded's minimum CPUs are 4-core, 4-thread i5s (i5-7500 and i5-6400).

  It is not too low to keep. Raising it would cut off about 1 Steam PC in 10.
- **About a quarter of Steam GPUs cannot run hardware RT.** 69% of all GPUs are RT-capable models that Steam names (RTX 20 and later, RX 6000 and later, Arc). Allowing for the 8.5% long tail and generic iGPU names, the true share is about **70–80% (inferred)**. The compute-tracer fallback is needed and stays needed.
- **Today the scene is limited by system RAM, not VRAM.** On the 4090 the default run used **491 MiB of scene, and the process peaked at 10.5 GiB of RAM**. The low-end profile used 216 MiB of scene and peaked at **5.45 GiB of RAM, already over its 5 GiB free**. On 8–16 GB machines (the bottom half of Steam), RAM runs out long before VRAM does.
- **A 4 GiB scene cannot be reached with today's buffers.** The bricks buffer is about 97% of the scene, and it is one storage binding. wgpu 30 clamps every storage binding to **2 GiB − 1 byte** on Vulkan.
  - The drivers' own limits are lower still for some vendors. AMD will not allocate one buffer over **2 GiB**. Intel Arc will not bind more than **1 GiB − 4 bytes**. NVIDIA caps one allocation at **4 GiB − 2 MiB**.
  - `storage_buffer` and `RingBuffers::grow` (`crates/render/src/tracer.rs:1010`, `:1254`) return an **error** past the binding limit. They do not degrade.
  - So the most the scene can be today is **about 2 GiB on NVIDIA and AMD, and about 1 GiB on Intel Arc**. Going past that needs the bricks split across several bindings.
- **Suggested scene budgets (in use; the GPU reserves about 2× that):** low end 512 MiB, mid 1 GiB, high 2 GiB (the binding limit), 4090 2 GiB now and 4 GiB once the bricks are paged.
  - Each budget should be capped at run time by the device's `max_storage_buffer_binding_size` and `max_buffer_size`, so an Arc card gets less instead of an error.
  - The 4 GiB limit set today is safe as a limit that never binds. It is not something the scene can grow into yet.

## 1. Sources

| Key | Source | Date or month | Used for |
|---|---|---|---|
| **S1** | [Steam Hardware & Software Survey](https://store.steampowered.com/hwsurvey/Steam-Hardware-Software-Survey-Welcome-to-Steam), main page (fetched 2026-12-16) | November 2026 | RAM, VRAM, physical CPUs, OS, resolution |
| **S2** | Steam survey [Video card page](https://store.steampowered.com/hwsurvey/videocard/) | July–November 2026 | All 101 listed GPUs with their 5-month history, DirectX class split |
| **S3** | Steam survey [processor manufacturer page](https://store.steampowered.com/hwsurvey/processormfg/) | July–November 2026 | Intel / AMD split by OS |
| **S4** | S1 via the Wayback Machine: snapshots [20241215](http://web.archive.org/web/20241215115806/https://store.steampowered.com/hwsurvey/Steam-Hardware-Software-Survey-Welcome-to-Steam), [20250615](http://web.archive.org/web/20250615083607/https://store.steampowered.com/hwsurvey/Steam-Hardware-Software-Survey-Welcome-to-Steam), [20251215](http://web.archive.org/web/20251215051436/https://store.steampowered.com/hwsurvey/Steam-Hardware-Software-Survey-Welcome-to-Steam), [20260619](http://web.archive.org/web/20260619175047/https://store.steampowered.com/hwsurvey/Steam-Hardware-Software-Survey-Welcome-to-Steam) | November 2024, May 2025, November 2025, May 2026 | The 24-month trend |
| **S5** | Jon Peddie Research, [Q3'26 AIB shipments](https://www.jonpeddie.com/news/q326-pc-graphics-add-in-board-shipments-decreased-9-9-from-last-quarter-to-11-2-million-units-with-a-cagr-to-2028-of-9-1/), 2026-11-30 (figures as summarised by the search result; the chart was not read directly) | Q3 2026 | Shares of new discrete-card sales |
| **S6** | Steam store API `appdetails` for Teardown (1167630), Enshrouded (1203620), Valheim (892970), Palworld (1623730), Indiana Jones and the Great Circle (2677660), DOOM: The Dark Ages (3017860), fetched 2026-12-16 | current | Requirements of comparable games |
| **S7** | Hytale, ["Hytale Hardware Requirements"](https://hytale.com/news/2025/12/hytale-hardware-requirements), 2025-12-01 | — | Hytale requirements |
| **S8** | Mojang, ["Minecraft: Java Edition System Requirements"](https://www.minecraft.net/en-us/article/minecraft-java-edition-system-requirements), 2026-07-21 | — | Minecraft Java requirements (Vulkan 1.3) |
| **S9** | Vintage Story, [system requirements](https://www.vintagestory.at/sysrequirements/) (fetched 2026-12-16) | — | Vintage Story requirements |
| **S10** | wgpu **30.0.1** source, the version pinned in `Cargo.lock`: `wgpu-hal/src/vulkan/adapter.rs:1494–1514, 1718–1726`, `wgpu-hal/src/dx12/adapter.rs:913–917`, `wgpu-hal/src/auxil/mod.rs:59`, `wgpu-types/src/limits.rs:189–201` | — | How wgpu derives `max_storage_buffer_binding_size` and `max_buffer_size` |
| **S11** | Vulkan Hardware Database (gpuinfo.org), Windows reports: [RTX 4090 #26220](https://vulkan.gpuinfo.org/displayreport.php?id=26220) (546.29), [GTX 1650 #27262](https://vulkan.gpuinfo.org/displayreport.php?id=27262) (546.65), [RX 6600 #39066](https://vulkan.gpuinfo.org/displayreport.php?id=39066) (25.5.1), [RX 9070 XT #40974](https://vulkan.gpuinfo.org/displayreport.php?id=40974) (25.8.1), [Arc B580 #35665](https://vulkan.gpuinfo.org/displayreport.php?id=35665), [Arc A770 #37286](https://vulkan.gpuinfo.org/displayreport.php?id=37286); [value spread of maxStorageBufferRange on Windows](https://vulkan.gpuinfo.org/displaydevicelimit.php?name=maxStorageBufferRange&platform=windows) | reports from 2024–2025 | Driver buffer limits per vendor |
| **S12** | Our 4090 runs of `client bench --streaming --real-time` for #380 (`t3-sparse-brick-index-380-69bc874`, default and `low` profiles, `bhayanakvoxel-bench/out/.../report.json`); `docs/measurements.md`; `docs/perf/resource-audit.md` follow-up 8 | 2026-12-16 | Measured scene, device and process memory |

**About the Steam survey:**
- It reports **physical cores** as "Physical CPUs". It does not report logical threads, so thread counts below are inferred.
- The VRAM table swings a lot from month to month. In November 2026, 8 GB went up 8.1 points and 16 GB went down 9.3; in May 2026, 16 GB was at 24%. So this note reads the trend across several months, not one month alone.
- VRAM entries of 2 GB or less are mostly integrated GPUs reporting shared memory **(inferred)**. Their share fell from 15.4% (November 2025) to 6.5% (November 2026), mostly in the 512 MB row (7.31% → 1.29%), which looks like a change in how they are reported **(inferred)**.

## 2. VRAM

Share of all Steam PCs, per survey month (S1, S4). "≤ 2" includes 128 MB, 512 MB and 1 GB.

| VRAM | Nov 2024 | Nov 2025 | May 2026 | **Nov 2026** |
|---|---|---|---|---|
| ≤ 2 GB | 13.2% | 15.4% | 9.4% | **6.5%** |
| 3–4 GB | 9.2% | 6.9% | 7.8% | **6.4%** (4 GB alone: 5.6%) |
| 6 GB | 12.4% | 10.2% | 6.1% | **7.1%** |
| 8 GB | 35.2% | 33.4% | 25.9% | **35.0%** |
| 10–12 GB | 22.7% | 22.7% | 15.6% | **23.4%** |
| 16 GB | 4.1% | 8.1% | 24.1% | **17.1%** |
| ≥ 20 GB | 2.6% | 2.8% | 9.5% | **2.8%** |
| Other | 0.8% | 0.6% | 1.8% | 1.8% |

Percentiles, worked out from the cumulative shares with "Other" left out:

| | p5 | p10 | p25 | Median | p75 | p90 |
|---|---|---|---|---|---|---|
| All PCs, Nov 2026 | 2 GB | **4 GB** | 8 GB | **8 GB** | 12 GB | 16 GB |
| More than 2 GB only (about discrete GPUs, **inferred**), Nov 2026 | 4 GB | **6 GB** | 8 GB | 8 GB | 12 GB | 16 GB |
| All PCs, Nov 2025 | 512 MB | 1 GB | 6 GB | 8 GB | 12 GB | 16 GB |
| More than 2 GB only, Nov 2025 | 4 GB | 6 GB | 8 GB | 8 GB | 12 GB | 16 GB |
| All PCs, Nov 2024 | 1 GB | 2 GB | 6 GB | 8 GB | 12 GB | 12 GB |

**Reading:**
- The median has been 8 GB for two years.
- The top end is moving up: 16 GB went from 4% (November 2024) to 17% (November 2026).
- The bottom end is moving slowly. 4 GB of VRAM or less is still about 1 Steam PC in 8.

## 3. System RAM

| RAM | Nov 2024 | Nov 2025 | May 2026 | **Nov 2026** |
|---|---|---|---|---|
| < 8 GB | 2.2% | 1.5% | 1.5% | **1.3%** |
| 8 GB | 10.0% | 7.9% | 7.8% | **7.3%** |
| 12 GB | 2.9% | 2.5% | 2.5% | **2.4%** |
| 16 GB | 46.0% | 40.9% | 41.1% | **41.4%** |
| 24–28 GB | 1.5% | 2.4% | 2.6% | **2.9%** |
| 32 GB | 31.7% | 37.0% | 36.9% | **37.4%** |
| 48–60 GB | 0.6% | 2.0% | 2.1% | **2.2%** |
| ≥ 64 GB | 4.0% | 5.1% | 4.8% | **4.6%** |

Percentiles, November 2026: p5 **8 GB**, p10 **12 GB** (8 GB or less is 8.6%), p25 16 GB, **median 16 GB**, p75 32 GB, p90 32 GB.

Two years earlier (November 2024) the p10 was 8 GB. The share with 8 GB or less fell from 12.1% to 8.6%.

How much of that RAM is free is **inferred**, since no survey reports it. A 16 GB Windows 11 PC with a browser and a launcher open has about 9–11 GiB free. An 8 GB PC has about 4.5–5.5 GiB free, which matches the 5 GiB in `Profile::LOW_END`.

## 4. CPU

Physical cores, share of all Steam PCs (S1, S4):

| Cores | Nov 2024 | Nov 2025 | May 2026 | **Nov 2026** |
|---|---|---|---|---|
| ≤ 2 | 4.3% | 3.2% | 3.1% | **2.7%** |
| 3–4 | 17.4% | 14.1% | 13.4% | **12.2%** |
| 5–6 | 31.1% | 28.6% | 28.2% | **27.3%** |
| 7–8 | 22.2% | 26.2% | 27.5% | **29.0%** |
| 10–12 | 12.2% | 12.5% | 12.4% | **12.5%** |
| 14–16 | 9.4% | 10.7% | 10.5% | **10.7%** |
| ≥ 18 | 3.5% | 4.7% | 5.0% | **5.5%** |

Percentiles, November 2026: p5 4 cores, **p10 4 cores**, p25 6, **median 8**, p75 10, p90 16. Two years earlier the median was 6 cores.

**Logical threads (inferred):**
- All AMD desktop Ryzen CPUs and most Intel CPUs before Arrow Lake have 2 threads per core on their performance cores. Intel's hybrid parts add E-cores with 1 thread each. Arrow Lake (Core Ultra 200S) has 1 thread per core.
- So the usual 4-core machine has 8 threads. The 4-core, 4-thread cohort (i5-6400, 7500, 9400F and the like) is a slice of the 12%.
- Inferred thread percentiles: **p10 about 8 threads** (with 4C/4T at about p5), **median about 12–16**, p90 about 24–32.

Vendor, Windows only (S3, November 2026): Intel 53.1%, AMD 46.9%. On Linux it is AMD 66.1%, Intel 32.6%.

## 5. GPU features

**Hardware ray tracing** (DXR, Vulkan ray query), worked out from all 101 GPUs Steam lists for November 2026 (S2), which together are 91.55% of PCs. The rest is "Other", 8.49%.

| Class | Share of all PCs | Notes |
|---|---|---|
| RT-capable, named models | **69.1%** | Every NVIDIA RTX (20 to 50 series, laptops too), AMD RX 6000/7000/9000, Radeon 780M, Intel Arc (including the Meteor Lake "Arc Graphics" iGPU) |
| No RT, named models | **18.6%** | GTX 16/10/900, RX 5000/500, Intel UHD/HD/Iris Xe, Vega iGPUs |
| Generic iGPU names that may or may not have RT | 3.8% | "AMD Radeon Graphics" and "Radeon(TM) Graphics" (RDNA2/3 on Ryzen 6000 and later, Vega before that), "Intel(R) Graphics" |
| Not named ("Other") | 8.5% | Long tail |
| **Estimated RT-capable share (inferred)** | **about 70–80%** | 69% plus some of the 12.3% that is unknown or ambiguous |

**Integrated graphics:** 9.8% of PCs are named iGPUs (Iris Xe 1.77%, AMD Radeon Graphics 1.70%, UHD 1.24%, and others). Counting the share of "Other" that is integrated **(inferred)**, the total is about **10–12%**.

**Discrete GPUs without RT:** about **13%** of PCs. The biggest are the GTX 1650 at 2.41%, GTX 1060 1.43%, GTX 1660 SUPER 1.36%, GTX 1050 Ti 1.12%, GTX 1660 Ti 0.86% and RX 580 1.14%.

**Below DX12 or Vulkan 1.2 class** (S2, November 2026):
- DirectX 12 GPUs: 90.53%. DirectX 11: 0.37%. DirectX 10: 0.19%. DirectX 9: 0.01%.
- "DirectX 8 GPUs and below": 8.90%. That is far too large to be literal. It looks like systems where Steam could not detect DirectX (Proton, macOS, unknown GPUs) **(inferred)**.
- So GPUs genuinely below DX12 class are under 1%.
- Every DX12-class GPU in the list has a Windows driver with Vulkan 1.2 or later. The exception is Haswell-era Intel HD 4600 (0.16%), which has no Windows Vulkan driver (**vendor knowledge, inferred**).

**New discrete cards (S5, Jon Peddie, Q3 2026):**
- Shares of 11.2 million cards shipped: NVIDIA 89%, AMD 9%, Intel 2%. A year earlier NVIDIA had 92%.
- Counting all PC GPUs including integrated ones (72.8 million): Intel 58%, NVIDIA 22%, AMD 20%.
- What is sold now is overwhelmingly RT-capable. The non-RT share on Steam is the installed base ageing out, at about 0.2 points every four months for the GTX 1650 alone (2.61% in July 2026, 2.41% in November).

## 6. The 15 most common GPUs

From S2, November 2026 (the PC video-card table). VRAM and RT support are **from the vendors' specifications as we know them (not re-fetched)**.

| # | GPU | Share | VRAM | HW RT |
|---|---|---|---|---|
| 1 | RTX 5070 | 3.91% | 12 GB | yes |
| 2 | RTX 3060 | 3.74% | 12 GB (also an 8 GB version) | yes |
| 3 | RTX 4060 Laptop | 3.61% | 8 GB | yes |
| 4 | RTX 4060 | 3.44% | 8 GB | yes |
| 5 | RTX 3050 | 3.26% | 8 GB (also a 6 GB version) | yes |
| 6 | RTX 5060 | 3.20% | 8 GB | yes |
| 7 | RTX 5060 Ti | 2.74% | 8 or 16 GB | yes |
| 8 | RTX 5060 Laptop | 2.70% | 8 GB | yes |
| 9 | **GTX 1650** | 2.41% | **4 GB** | **no** |
| 10 | RTX 4060 Ti | 2.22% | 8 or 16 GB | yes |
| 11 | RTX 3060 Ti | 2.10% | 8 GB | yes |
| 12 | RTX 3070 | 1.96% | 8 GB | yes |
| 13 | RTX 5070 Ti | 1.95% | 16 GB | yes |
| 14 | RTX 5080 | 1.84% | 16 GB | yes |
| 15 | RTX 4050 Laptop | 1.81% | 6 GB | yes |

Next come Intel Iris Xe (1.77%, integrated, no RT) and AMD Radeon Graphics (1.70%, integrated). The first AMD discrete card is the RX 9070 XT at 1.68% (16 GB, RT). The RTX 4090 is at 0.71%, and the RTX 5090 at 0.43%.

## 7. OS and resolution

| OS | Nov 2024 | Nov 2025 | May 2026 | **Nov 2026** |
|---|---|---|---|---|
| Windows (all) | 96.56% | 94.79% | 93.85% | **93.57%** |
| — Windows 11 | 52.98% | 65.59% | 69.76% | **73.17%** |
| — Windows 10 | 43.31% | 29.06% | 23.99% | **20.28%** |
| Linux (all) | 2.03% | 3.20% | 3.99% | **4.18%** (SteamOS 0.91%) |
| macOS | 1.41% | 2.02% | 2.16% | **2.25%** |

Primary display resolution (S1, S4):

| Resolution | Nov 2024 | Nov 2025 | **Nov 2026** |
|---|---|---|---|
| 1920 × 1080 | 55.98% | 52.83% | **49.92%** |
| 2560 × 1440 | 19.75% | 20.79% | **22.25%** |
| 2560 × 1600 | 4.62% | 5.20% | **5.37%** |
| 3840 × 2160 | 4.21% | 4.83% | **5.11%** |
| 3440 × 1440 | 2.51% | 3.06% | **3.27%** |
| 1920 × 1200 | 1.45% | 2.07% | **3.05%** |
| 1366 × 768 | 2.90% | 2.40% | **2.15%** |

So 1080p-class is still half of Steam, about 30% are at 1440p-class, and 5% are at 4K.

## 8. What comparable games ask for

| Game (source) | Minimum | Recommended |
|---|---|---|
| **Hytale** (S7, 2025-12) | i5-7500 / Ryzen 3 1200 (4C/4T); 8 GB RAM with a discrete GPU, 12 GB with an iGPU; GTX 900 / RX 400 / Arc A, or UHD 620 / Vega 6; OpenGL 4.1, "may require Vulkan 1.3 and DirectX 12" later; 1080p30 Low | i5-10400 / Ryzen 5 3600; 16 GB; Iris Xe / 660M; 1080p60 High |
| **Minecraft Java** (S8, 2026-07) | 4 cores (i3-10100 / Ryzen 3 3100); 8 GB RAM with a discrete GPU, 12 GB with an iGPU; Vulkan 1.3 GPU with ≥ 2 GB (GTX 950 / RX 460 / Arc A310); 1080p30 | 16 GB; i5-12400 / Ryzen 5 5600; 6 GB VRAM (RTX 2060 / RX 5600 XT); 1080p60 |
| **Enshrouded** (S6) | i5-6400 (4C/4T) / Ryzen 5 1500X; **16 GB**; GTX 1060 **6 GB** / RX 580 6 GB / Arc A380 | i7-8700 / Ryzen 7 2700X; 16 GB; RTX 2070 Super / RX 6700 XT (6 GB) |
| **Teardown** (S6) | Quad core; 8 GB; GTX 1060, **4 GB VRAM**; no iGPU | i7; 8 GB; GTX 1080, 4 GB |
| **Vintage Story** (S9) | 2nd-gen i3/i5 (2 threads); 8 GB; GT 440 or a 2016+ iGPU; OpenGL 4.3 | Any Ryzen or 4th-gen i5/i7 (2C/4T); 16 GB; GT 1030 / RX 560 |
| Valheim (S6) | 4 cores at 2.6 GHz; 8 GB; GTX 950 | 16 GB; GTX 1060 / RX 580 |
| Palworld (S6) | i5-9400F; 16 GB; GTX 1660 | 32 GB; RTX 3060 Ti |
| **Indiana Jones and the Great Circle** (S6, RT required) | i7-10700K / Ryzen 5 3600; 16 GB; **RTX 2060 SUPER 8 GB / RX 6600 8 GB / Arc A580**; 1080p60 Low | 32 GB; RTX 3080 Ti 12 GB; 1440p60 |
| **DOOM: The Dark Ages** (S6, RT required) | 8C/16T (Ryzen 7 3700X); 16 GB; **RT GPU with 8 GB** (RTX 2060 SUPER / RX 6600) | 32 GB; 10 GB RT GPU (RTX 3080) |

**Reading:**
- Voxel and survival-crafting games still set their floor at 4 cores, 8 GB RAM and a 2–4 GB GTX 900/1000-class GPU. Teardown, the nearest technically (traced small voxels), says 4 GB of VRAM.
- Games that require RT set their floor at an 8 GB RTX 2060 SUPER or RX 6600 with 16 GB of RAM. A game in that class leaves out the 25% without RT.

## 9. wgpu and driver buffer limits

### What wgpu 30.0.1 reports (S10)

- **Vulkan** (our only backend: `desc.backends = wgpu::Backends::VULKAN`, `crates/render/src/lib.rs:91`):
  - `max_storage_buffer_binding_size` = min(`maxStorageBufferRange`, **2³¹ − 1**). wgpu clamps it to `MAX_I32_BINDING_SIZE` whatever the driver says.
  - `max_buffer_size` = min(`maintenance4.maxBufferSize`, `maintenance3.maxMemoryAllocationSize`). On Linux and Android it is also capped at 2³¹ − 1 for any vendor but NVIDIA; elsewhere at 2⁵².
- **DX12** (not used by us): `max_buffer_size` = 2³¹ − 1 and `max_storage_buffer_binding_size` = 2³¹ − 1, for every vendor.
- wgpu-core lowers both limits to u32 range only when `VALIDATION_INDIRECT_CALL` is on. That is above 2 GiB anyway, so it changes nothing here.

### What the drivers report, Windows Vulkan (S11), and what wgpu 30 then gives

| Vendor (report) | maxStorageBufferRange | maxMemoryAllocationSize | maxBufferSize | **wgpu binding limit** | **wgpu buffer limit** |
|---|---|---|---|---|---|
| NVIDIA RTX 4090 and GTX 1650 (546.xx) | 4 294 967 295 | 4 292 870 144 | 1 TiB | **2 GiB − 1** | **4 GiB − 2 MiB** |
| AMD RX 6600 (25.5.1), RX 9070 XT (25.8.1), Deck GPU on Windows | 4 294 967 295 | 2 147 483 648 | 2 147 483 648 | **2 GiB − 1** | **2 GiB** |
| Intel Arc A770, B580 | **1 073 741 820** | 4 294 901 760 | 4 GiB | **1 GiB − 4** | **4 GiB − 64 KiB** |

Across all Windows reports in the database (S11), `maxStorageBufferRange` is 4 294 967 295 in 2 319 reports, 1 073 741 820 in 278, 134 217 728 (128 MiB, old drivers) in 179, and 2 147 483 647 in 48.

### Our scene buffers

`Tracer` holds the scene as **five storage buffers**: the header, the region table, the regions, the brick references and the bricks (`RingBuffers::grow`, `crates/render/src/tracer.rs:1240–1310`).

- `storage_buffer` (`tracer.rs:1010`) and `grow` (`tracer.rs:1254`) both read `max_storage_buffer_binding_size`. Above it they **return an `Err`**: "needs N bytes, more than the device's limit". The scene does not get coarser; it fails.
- The device is asked for the adapter's own limits (`DeviceRequest::limits`, `lib.rs:342`), so the binding limit is what the table above says.
- The bricks buffer dominates. At full size there is 1.0 reference word and 33.95 brick words per brick (`docs/measurements.md`, sizing constants), so bricks are about **97%** of the scene's bytes.

**So a 4 GiB scene is not reachable without splitting the bricks buffer.**

| Device | The most the scene can be today (about the bricks binding ÷ 0.97) |
|---|---|
| NVIDIA | about **2 GiB** (binding limit) |
| AMD | about **2 GiB** (binding limit and buffer limit) |
| Intel Arc | about **1 GiB** (binding limit) |

Past those sizes the tracer errors. With a 4 GiB limit and no cap from the device, an Arc card whose scene grows past 1 GiB would fail where it should degrade.

Two fixes:

1. **Now, small:** cap the scene budget per device at min(budget, `max_storage_buffer_binding_size`, `max_buffer_size`) less the spare room, and coarsen the LOD bias when it is reached, as the RAM budget already does.
2. **To pass 2 GiB:** page the bricks into N buffers of at most min(binding limit, buffer limit). A 1 GiB page works on every vendor. The shader picks the page from the high bits of the brick's word offset; offsets are u32 words, so 16 GiB is addressable.
   - This costs one more storage binding per page (four for 4 GiB). Each page is its own allocation, which also suits AMD's 2 GiB allocation cap.
   - wgpu's `STORAGE_RESOURCE_BINDING_ARRAY` would hold them as one binding array, but plain separate bindings are more portable **(inferred design; not prototyped)**.

## 10. What our renderer measured on the 4090 (S12, 2026-12-16, #380 head `69bc874`)

| Run | Scene in use (peak) | Scene reserved on the GPU | Device reserved (all of the allocator's blocks) | Device allocated | Process RAM peak |
|---|---|---|---|---|---|
| Default (4090: hardware RT, bias 1.0) | 491 MiB | 971 MiB | **2 818 MiB** | 1 745 MiB | **10 757 MiB** |
| `--profile low-end` (compute tracer, 4 threads, bias 1.5) | 216 MiB | 430 MiB | **1 513 MiB** | 794 MiB | **5 455 MiB** |

What this shows:
- The GPU reserves **about 2× the scene in use** (room for growth and garbage). A buffer that grows also keeps its old copy until the copy is done.
- Besides the scene, the device holds about **1.85 GiB** on the default run and **about 1.1 GiB** on the low-end run. That covers render targets, clouds, the GI cache, and on the hardware path the BLAS pool and the 384–512 MiB of spare allocator blocks.
- **The low-end run's process peak (5.45 GiB) is over the 5 GiB that `Profile::LOW_END` says is free.** That is a floor problem today, independent of the scene limit.
- The resource audit's RAM model (follow-up 8) is about 830 MiB + 8 030 MiB ÷ bias². At bias 1.0 that needs about 9.7 GiB free: **a median 16 GB PC is right at the edge of bias 1.0 (inferred)**.

## 11. Recommended tiers

The tiers are measured against "a machine that runs modern 3D games". That leaves out PCs with ≤ 2 GB of VRAM or under 8 GB of RAM, about 8% of Steam.

| Tier | Where it sits | Threads | RAM (free) | VRAM | HW RT | Resolution | Reference GPUs |
|---|---|---|---|---|---|---|---|
| **Low (the floor)** | p5–p10 | **4** (4C/4T; most p10 machines have 8) | **8 GB (5 GiB)** | **4 GB** | **no** (compute tracer) | 1080p output, traced lower | GTX 1650, RX 570/580, GTX 1060 6 GB, RX 6500 XT |
| **Mid** | median | 12–16 (6–8 cores) | 16 GB (about 10 GiB) | 8 GB | yes | 1080p or 1440p | RTX 3060, 4060, 5060, RX 6600/7600 |
| **High** | p90 | 24–32 (16 cores) | 32 GB (about 25 GiB) | 16 GB | yes | 1440p or 4K | RTX 5070 Ti, 5080, 4080, RX 9070 XT |
| **Ceiling (the 4090 PC)** | top 1% | 32 | 18.7 GiB free (measured) | 24 GB | yes | 4K | RTX 4090, 5090 |

### Scene budget per tier

These are scene bytes **in use**, as `scene_used_peak_mib` gates them. They come from the arithmetic below (**inferred** from S12 and the survey):

- VRAM free for the scene = the card's VRAM, less the Windows and driver share (about 0.5 GiB on a 4 GB card, about 1 GiB on bigger cards; **inferred**), less the non-scene memory measured in S12 (1.1 GiB on the compute path, 1.9 GiB on the hardware path, more at 4K).
- That free VRAM is the scene's *reserved* bytes, so the scene in use is half of it.
- The result is then capped by RAM (S12's model), and by the binding limit from section 9.

| Tier | VRAM allows (in use) | RAM allows (in use) | Binding allows | **Budget** |
|---|---|---|---|---|
| Low | about 1.2 GiB | about 0.2–0.25 GiB (measured 216 MiB at bias 1.5) | 2 GiB | **512 MiB** (2× today's measured, for the trees and Biomes to come) |
| Mid | about 2.5 GiB | about 0.5 GiB at bias 1.0 | 2 GiB | **1 GiB** |
| High | about 6 GiB | about 1–2 GiB with bias below 1.0 (#230) | 2 GiB (1 GiB on Arc) | **2 GiB** |
| 4090 | about 9–10 GiB | about 0.8–1 GiB at today's RAM per brick | 2 GiB | **2 GiB now; 4 GiB once the bricks are paged and the CPU side is leaner** |

### Answers to the questions asked

- **Is the 4 GB / 8 GB / 4-thread / no-RT low end still right?** Yes. It is a little below the 10th percentile on every axis, matches Teardown's and Hytale's floors, and covers the 9th most common GPU on Steam. It is not too high.
  - The non-RT part matters most: about 25% of Steam has no RT, and 13% has a discrete card without RT.
  - Over the next two years the 4 GB / no-RT cohort will thin, but slowly: the GTX 1650 lost 0.2 points between July and November 2026. Revisit after the showcase, not now.
- **What should `--profile low-end` pin?**
  - Keep: 4 logical processors, 5 GiB of memory, 4 GiB of video memory, no ray queries, bias from the RAM model.
  - Add an output of **1920 × 1080**, if the profile does not set it already.
  - Add a **scene budget of 512 MiB** in use.
  - Make the gate also hold the **process's RAM peak under 5 GiB** in the low-end run, which it misses today at 5.45 GiB.
- **Is 4 GiB on the 4090 sensible?** As a limit that never binds, yes: the VRAM is there (about 8 GiB reserved plus 2 GiB of other buffers on a 24 GB card). As a size the scene can reach, no: wgpu's 2 GiB − 1 binding clamp makes it fail at about 2 GiB, and RAM runs out first. A 2 GiB limit says what is true today; 4 GiB fits once the bricks are paged.
- **Is about 2 GiB on the low end sensible?** No. A 4 GB card cannot hold 2 GiB of scene: that would be about 4 GiB reserved, plus 1.1 GiB of other buffers. And 5 GiB of RAM carries about 0.25 GiB of scene. A 2 GiB low-end limit would never catch a regression. **512 MiB** would.

## 12. Follow-ups (for you to decide; nothing here changes a gate)

1. Cap the scene per device by `max_storage_buffer_binding_size` and `max_buffer_size`, so an Arc card or a large scene degrades instead of hitting the `Err` in `storage_buffer` and `grow`.
2. Page the bricks buffer (N bindings of ≤ 1 GiB) before any scene budget above 2 GiB means anything.
3. The low-end profile's process peak (5.45 GiB) is over its 5 GiB of free memory: tighten the RAM model or the low-end bias.
4. Read the adapter's real VRAM (`VK_EXT_memory_budget` via wgpu-hal, or DXGI). Today it is unknown on the default profile (`video_memory_mib: None`), so the VRAM-derived budgets above can only be set by flag. The resource audit already lists this for the clouds.
5. Consider gating the scene limit per tier: low 512 MiB, default 1 GiB on the bench's 1080p-class run, 4090 2 GiB. Not one number for every machine.
