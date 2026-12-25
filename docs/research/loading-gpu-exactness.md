# Can a GPU build ground that is bit-identical to the CPU?

Research for #553, part of the loading map #551. Done 2026-12-25. Reading and analysis only: nothing was built or run.

Labels: **[source]** a linked source says it. **[code]** read in this repo or in the pinned crates. **[calc]** our arithmetic, sum shown. **[inference]** our reasoning. **[recommendation]** what we would do.

## Verdict: safe with conditions, for whole numbers only

- **Whole numbers (integers): safe with conditions.** The specs give one answer for 32-bit and 64-bit add, multiply and bit operations on every card. The traps are few and known. The newest reports for every target card we checked list 64-bit integers.
- **Decimal numbers (floats), as the generator is written now: not safe.** WGSL lets the compiler reorder and fuse float maths, and gives no way to forbid it. `planet-gen` is mostly `f64`, which WGSL does not have at all without an optional feature.
- **"Proven exact" has a limit.** The specs can promise the result; they cannot promise that a driver compiles it correctly. Wrong integer results from drivers were reported in 2026. No test run on our machines proves anything about a player's driver.

### Conditions

1. The generator's per-brick code is rewritten in integers, and the CPU runs the same integer maths. This changes the world (the one allowed change).
2. Every shift amount is masked in our own WGSL (`x >> (s & 31u)`, `& 63u` for 64-bit). naga does not do it for us.
3. naga's runtime checks stay on (they guard division and `%`), and naga stays pinned.
4. No floats, no subgroup operations, and no output that depends on which invocation ran first.
5. Each machine runs a self-test on fixed bricks before it trusts its GPU, and the CPU re-builds a small random sample of bricks while playing. Either mismatch switches that machine to the CPU.
6. The CPU generator stays, as the reference and the fallback. The dedicated server needs it anyway (it must not depend on wgpu).

## What it means for us

- **It is a rewrite, not a port.** `crates/planet-gen/src` mentions `f64` 4572 times, `u64` 677, `i64` 89 and `f32` 42 [code, text count]. The result is two copies of the same maths (Rust and WGSL) that must stay in step. Compiling one Rust source for both (rust-gpu) was not researched here.
- **ADR 0003 needs an amendment** if the GPU builds ground that can be touched. Its guard today is CI hash tests, a check on join, and brick fingerprints near Edits. A rare GPU error far from any Edit would pass unnoticed, hence condition 5.
- **The float world map can stay on the CPU** [inference]. It is built once; the CPU can turn what the shader needs into integers and upload them. Which stages must move is #558's question.
- **For you to decide:** is "defined by the spec, tested in CI, self-tested and spot-checked on each machine" enough to count as "proven exact"? A mathematical proof covering every driver is not available.

## 1. What the specs promise for integers

| Operation | WGSL | SPIR-V underneath | Do we have to act? |
| --- | --- | --- | --- |
| add, subtract, multiply | wraps modulo 2^width | `OpIAdd`/`OpIMul` keep the low bits | Rust side must use `wrapping_*` |
| shift by ≥ width | amount is taken modulo the width | result is **poison** | **Yes: mask it** |
| divide by 0 | `a / 0` = `a`, `a % 0` = 0 | undefined | naga guards it |
| `MIN / -1` | `MIN`, `%` gives 0 | undefined | naga guards it |
| signed `%`, negative operand | truncates, sign of the dividend | `OpSRem` can be poison without `maintenance8` | naga works around it |
| float → int | clamps to the target range | undefined if it does not fit | naga clamps; we should not need it |
| `and`, `or`, `xor`, compare | exact | exact | no |

Sources: [WGSL](https://www.w3.org/TR/WGSL/) (integer types, arithmetic and shift expressions, conversions) and [SPIR-V](https://registry.khronos.org/SPIR-V/specs/unified1/SPIRV.html) (`OpShiftLeftLogical`, `OpIMul`, `OpSDiv`, `OpSRem`, `OpConvertFToS`) [source].

What the pinned naga 30.0.1 does when it writes SPIR-V [code]:

- `back/spv/writer.rs`: integer divide and modulo get a guard for zero and `MIN / -1`; signed `%` is always written as `a - b * (a / b)`. These guards go away if a shader module is created without runtime checks.
- `back/spv/block.rs`: shifts are written as the raw SPIR-V shift with **no mask**. This is an open gap: [wgpu PR #11536](https://github.com/gfx-rs/wgpu/pull/11536) (not merged) says the same [source].
- `back/spv/block.rs`: float-to-int casts are clamped.

**64-bit.** WGSL itself has no 64-bit integers. wgpu adds `i64`/`u64` behind the native-only feature [`SHADER_INT64`](https://docs.rs/wgpu/latest/wgpu/struct.Features.html), which maps to Vulkan's `shaderInt64` [source; code: `wgpu-hal` `vulkan/adapter.rs`]. We request no such feature today (`crates/render/src/lib.rs`) [code]. Without it, 64-bit maths is built from pairs of `u32`. We found no 32×32→64 multiply in the WGSL spec, so each one costs four 16-bit partial products [inference].

## 2. Which cards lack the features

From the newest report we found for each card at [vulkan.gpuinfo.org](https://vulkan.gpuinfo.org/) on 2026-12-25 [source]. These are single user-submitted reports, not every driver.

| Card and driver | `shaderInt64` | `shaderFloat64` | f32 denormals preserved | f32 round-to-nearest mode |
| --- | --- | --- | --- | --- |
| [GTX 1650, Windows 621.47](https://vulkan.gpuinfo.org/displayreport.php?id=54307) | yes | yes | **no** | yes |
| [GTX 1650, Linux 620.73](https://vulkan.gpuinfo.org/displayreport.php?id=53877) | yes | yes | **no** | yes |
| [RX 570, AMD Windows 2.0.213](https://vulkan.gpuinfo.org/displayreport.php?id=48107) | yes | yes | yes | yes |
| [RX 570, AMD Windows 2.0.116 (Vulkan 1.1)](https://vulkan.gpuinfo.org/displayreport.php?id=53447) | yes | yes | not reported | not reported |
| [RX 570, AMD Linux 2.0.270](https://vulkan.gpuinfo.org/displayreport.php?id=24157) | yes | yes | yes | yes |
| [RX 570, Mesa RADV 26.2.5](https://vulkan.gpuinfo.org/displayreport.php?id=52997) | yes | yes | yes | yes |
| [Arc A750, Windows 101.9175](https://vulkan.gpuinfo.org/displayreport.php?id=53443) | yes | **no** | yes | yes |
| [UHD 630, Windows 101.2146](https://vulkan.gpuinfo.org/displayreport.php?id=54501) | yes | yes | yes | yes |

Across all Windows reports, about 94% list `shaderInt64` and 84% `shaderFloat64` ([feature list](https://vulkan.gpuinfo.org/listfeaturescore10.php?platform=windows)) [source]. The reports lacking `shaderInt64` that we scanned are largely old drivers, older integrated Intel, mobile and software devices [inference from the device list]. So require the feature for the GPU path and fall back to the CPU without it.

## 3. Decimal maths

WGSL [source: [spec](https://www.w3.org/TR/WGSL/#floating-point-evaluation)]:

- "An implementation may reassociate operations", and may fuse them if the result is at least as accurate.
- No rounding mode is specified, subnormals may be flushed, signed zero may be ignored, and infinities and NaN may be assumed absent.
- `x / y` is allowed 2.5 ULP. There is no `precise` qualifier.

Vulkan [source: [SPIR-V environment](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/appendices/spirvenv.adoc)]:

- Add, subtract, multiply and fused multiply-add are correctly rounded. The direction is implementation-defined unless a rounding execution mode is declared.
- Division is 2.5 ULP. `sqrt()` is "Inherited from 1.0 / inversesqrt()", so it is **not** correctly rounded, unlike `f64::sqrt` or `f32::sqrt` on the CPU.
- Operations may be rearranged unless each result carries `NoContraction`.

naga 30.0.1 writes no `NoContraction`, no rounding or denormal execution mode, and no fast-math decoration [code: `back/spv`]. So WGSL through wgpu cannot ask for exactness.

A strict mode exists only by hand-writing SPIR-V and loading it with [`PASSTHROUGH_SHADERS`](https://docs.rs/wgpu/latest/wgpu/struct.Features.html): `NoContraction` everywhere, round-to-nearest, and no `/` or `sqrt` without a correction step. The GTX 1650 cannot preserve f32 denormals (table above), and one RX 570 driver reports none of the controls. naga's SPIR-V reader also drops `NoContraction` ([wgpu #10986](https://github.com/gfx-rs/wgpu/issues/10986)), and that report shows an RTX 5080 fusing `a*b+c` once the decoration was gone [source]. **We would not do this** [recommendation].

`f64` needs `SHADER_F64`, which the Arc A750 lacks and which wgpu documents as "frequently between 16 and 64 times slower than 32-bit" [source: wgpu Features].

## 4. Known driver and shader-compiler bugs

| Report | What went wrong | State |
| --- | --- | --- |
| [wgpu #11536](https://github.com/gfx-rs/wgpu/pull/11536) | naga does not mask shift amounts | open |
| [wgpu #8191](https://github.com/gfx-rs/wgpu/issues/8191), [#9578](https://github.com/gfx-rs/wgpu/issues/9578) | signed `%` wrong on NVIDIA; one user got different answers for a literal and a variable operand | fixed by [#9674](https://github.com/gfx-rs/wgpu/pull/9674), 2026-07-01; our naga has the work-around |
| [NVIDIA forum, 2026-12-22](https://forums.developer.nvidia.com/t/linux-rtx-5090-615-71-09-vulkan-compute-shader-compiler-returns-incorrect-results-for-dynamic-ivec4-component-indexing/393310) | RTX 5090, driver 615.71.09: 962 of 1,283 integers wrong with dynamic `ivec4` indexing; **correct on lavapipe** | unanswered when read |
| [libvmaf-fast README](https://github.com/4KVCD/libvmaf-fast#readme) | Intel read a push-constant array as zeros in a loop; AMD (780M, 8060S) read some table entries as zero; "A miscompiled shader gives wrong numbers, not an error" | worked round in their shaders |
| [VMAFx #3302](https://github.com/VMAFx/vmafx/issues/3302) | their account: NVIDIA lowered `subgroupAdd(int64)` wrongly when few threads were active | replaced by their own reduction |
| [wgpu #6081](https://github.com/gfx-rs/wgpu/issues/6081) | NVIDIA pipeline compile failure with `array<i64>` (wgpu 22) | open |

All [source]; we reproduced none of them. A [2026 WGSL fuzzing paper](https://www.doc.ic.ac.uk/~afd/papers/2026/SPLASH-ISSTA-WGSLsmith.pdf) (WGSLsmith) reports 12 confirmed bugs across Tint, naga, DXC and Mesa, 8 fixed, and says current WebGPU implementations now follow the spec for integer overflow and division by zero [source]. We searched for more AMD integer bugs only briefly.

## 5. Projects that rely on exact GPU results

None of them trusts the GPU blindly:

- **ethminer** (integer proof of work): the CPU re-computes every solution the GPU finds and logs "GPU gave incorrect result" ([Farm.cpp](https://github.com/ethereum-mining/ethminer/blob/master/libethcore/Farm.cpp)) [source]. Same hardware point: overclocked cards are wrong sometimes.
- **libvmaf-fast** (Vulkan compute, claims bit-exact with the CPU): tells callers to run its `probe()` self-tests "before trusting a GPU" ([README](https://github.com/4KVCD/libvmaf-fast#readme)) [source].
- **GpuOwl / PRPLL** (prime search): runs a mathematical error check (Gerbicz) during long GPU runs ([example report](https://github.com/preda/gpuowl/issues/353)) [source].

We found no game that builds authoritative, player-touchable terrain on the GPU and relies on it matching a CPU server. That is a gap in our search, not proof there is none; #552 covers engines.

## 6. Writing the generator in whole numbers

`crates/planet-gen/src/noise.rs` already limits itself to `+ - * /`, `sqrt` and a wrapping integer hash [code]. It is still `f64`.

**Coordinates.** Radius up to 200 km (ADR 0015), Voxel 5 cm: 200,000 / 0.05 = 4,000,000 Voxels from the centre [calc].

- A position fits `i32`. With 8 fraction bits it still fits: 4,000,000 × 256 = 1.02 × 10⁹ < 2.15 × 10⁹ [calc].
- A squared distance does not: 3 × 4,000,000² = 4.8 × 10¹³, which needs 46 bits [calc]. Use `u64`, or compute heights relative to a nearby reference point so the numbers stay small.

**Noise.** Keep the lattice cell a power of two (`noise.rs` already does for `lattice_gradient`), so the cell is a shift and the fraction is exact.

- In pure 32-bit maths the fade curve's largest product is about 15 × 2^(2f) for f fraction bits, so f ≤ 13 [calc].
- 13 bits means an input step of cell/8192. That reaches one Voxel at a cell of 8192 × 5 cm ≈ 410 m [calc]. Octaves with bigger cells need 64-bit intermediates.
- An earlier measurement on the CPU: Q16.16 Perlin 27.7 ns a sample against 25.1 ns for `f64`, about 10% slower ([deterministic-generation.md](deterministic-generation.md) §1.2). No GPU measurement exists.

**Hash cost.** Today's hash is 64-bit. One 3D sample needs 14 64-bit multiplies if the shared products are computed once (2 + 2 + 2 for the axes, 8 for the corners) [calc]. Mesa turns one 64-bit multiply into one 32×32→64 multiply (low and high word) and two 32-bit multiplies, so about four ([`nir_lower_int64.c`](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/compiler/nir/nir_lower_int64.c); AMD's options in [`ac_nir.c`](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/amd/common/nir/ac_nir.c), NVK's in [`nak/api.rs`](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/nouveau/compiler/nak/api.rs)) [source]. That is about 56 32-bit multiplies against 14 for a 32-bit hash [calc]. Since the world changes once anyway, **move to a 32-bit hash** [recommendation]. We found nothing on the cost inside NVIDIA's or AMD's own Windows compilers.

**Square root.** Prefer comparing squares. Where a root is needed, use an integer root: bit by bit, or an `f32` guess followed by `while r*r > n` / `while (r+1)*(r+1) <= n` corrections. The loop ends on the same integer whatever the guess was, so the float's inexactness cannot leak out, as long as the loop is not cut short [inference]. Rust must compute the same floor.

**Domain warp.** Noise returns a fixed-point value; multiply by an integer amplitude, shift, add to the fixed-point position, sample again. Nothing new beyond choosing widths [inference].

**Division and shifts.** Rust and WGSL both truncate integer division toward zero. For a floor on negative numbers, shift right (arithmetic on `i32`) rather than divide.

## 7. Testing when CI has no GPU

CI has no GPU, but it already installs **lavapipe** (software Vulkan) on the Linux jobs so render tests can create a device (`.github/workflows/ci.yml`) [code]. So shaders can run in CI.

[recommendation]:

1. **Differential test in CI**: run the WGSL on lavapipe over many bricks and the edge values (0, -1, `MIN`, `MAX`, every shift amount, both planet radius limits) and compare byte for byte with Rust. Feed inputs from buffers, not literals, so the compiler cannot fold them away.
2. **Static checks in CI**, over naga's parsed shader: fail on any float type in the generator shaders, and on any shift whose amount is not a constant or masked.
3. **On real cards**: the same test as a command, run on the 4090 and on any other card we can borrow, again after driver updates.
4. **On each player's machine**: the self-test at start (cache the pass by driver version), then the CPU sample while playing. Log mismatches with card and driver.

Limits: lavapipe passing says nothing about NVIDIA or AMD (see the RTX 5090 report above). A self-test catches systematic miscompiles of the paths it exercises, not a bug that shows on rare inputs. We have no GTX 1650 or RX 570 to test on as far as the repo shows, so for those cards items 4 and the fallback are the coverage.

## 8. Checking `deterministic-generation.md` §3

| Claim there | Verdict now |
| --- | --- |
| Float maths cannot be authoritative on the GPU | **Holds** (re-checked against current specs and naga 30.0.1) |
| Integer-only is exact on paper | **Holds, with a gap**: naga does not mask shifts |
| No 64-bit integers without the native-only `SHADER_INT64` | **Holds**; the target cards we checked all report it |
| CI runners have no GPUs | **True but incomplete**: CI already runs lavapipe |
| Driver bugs would only show on players' machines | **Partly**: a self-test at start and CPU sampling catch them there, with a fallback |
| "Not worth trying even for integer math in the Vertical slice" | Was about that stage. You have since allowed GPU ground if proven exact (#551) |

## Not found or not done

- No GPU timing for integer noise, and no figure for 64-bit multiply cost under NVIDIA's or AMD's Windows compilers.
- No shipped game doing authoritative GPU terrain (limited search).
- No driver-by-driver survey: one report per card and driver family.
- Nothing was run. No bug listed here was reproduced by us.
