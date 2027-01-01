# Changelog

## Unreleased

### Added

- **`--general-1d`:** an opt-in, fail-closed route for HEC-RAS 6.6 1D finite-difference unsteady plans, with storage
  areas and connections, lateral and inline structures, gates, bridges, culverts, multiple openings and
  junctions. It writes the plan HDF, `.bNN` and `.xGG` from the project text and the geometry that HEC-RAS 6.6 compiled.
  Anything outside the feature set is refused by name with a `general_1d.*` key (exit 3) and nothing is written
  ([docs/usage.md](docs/usage.md#general-1d-route)).
- **`--short-id-from-hdf`:** with `--general-1d`, a plan whose `Short Identifier` differs from `Plan ShortID` in the
  `.pNN.hdf` next to it is refused with `general_1d.short_id`, because the solver would reject the sidecars. This flag writes the
  identifier of the HDF instead.
- Library: `build_general_1d` and `General1dOptions`.

### Known limits

- The native comparisons of `--general-1d` cover 19 plans of the HEC-RAS 6.6 example projects at one core. 18 are
  equivalent; one execution sidecar differs in the last digit of one elevation
  ([docs/validation.md](docs/validation.md#general-1d-route)).
- The compiled geometry is checked against the most used settings of the geometry text, but not against all of them. See
  [docs/known-gaps.md](docs/known-gaps.md#general-1d-route).

## 0.2.0 (2026-12-31)

Experimental; not for regulatory use.

### Added

- **`--general-2d`:** an opt-in, fail-closed route without pinned inputs, for one 2D diffusion-wave area
  compiled by HEC-RAS 7.0.2 or 6.6. Every text record and compiled table must be known and consistent;
  anything else is refused by name with `general_2d.feature` (exit 3) and nothing is written
  ([docs/usage.md](docs/usage.md#general-2d-route)). It supports:
  - Flow hydrographs on external and internal boundary lines.
  - Normal-depth outlets, or one stage-hydrograph outlet: a constant stage in 7.0.2, a constant or
    varying one in 6.6.
  - Project paths with spaces, and POSIX (Linux) project paths in 7.0.2.
  - Automatic core counts resolved for the target host in 7.0.2 (`--host-processors`, then
    `FAST_PRECOMPUTE_HOST_PROCESSORS`, then the build host). A card above the host count is refused.
  - The `Reproducibility Mode=0` plan attribute that HEC-RAS 7.0.2 writes.
- **HEC-RAS 6.6 one-core 2D plans:** a pinned route for eight plans, each admitted only when its inputs
  and exported geometry match their fingerprints. Six match the native pre-solve files under the strict
  comparison; two differ by one float32 step in eight precipitation weights and are reported as partial
  matches ([docs/validation.md](docs/validation.md#hec-ras-66-legacy-model-support)).

### Changed

- `--report` is checked before the build. It cannot replace an input, a bundle file or any file that is
  not an earlier report, and a build whose report cannot be delivered publishes no bundle.

### Known limits

- Known limits: a few valid native interior inflow lines (8 of 289 in testing, e.g., clipped middle cells with no face-chain edge or native station/face quirks) are refused fail-closed (exit 3), and native geometry without a land-cover layer is not yet admitted.
- The native comparisons of `--general-2d` cover one model. See
  [docs/known-gaps.md](docs/known-gaps.md#general-2d-route).

## 0.1.0 (2026-12-11)

First release. Experimental; not for regulatory use.

### What the engine does

- Builds the pre-solve bundle that HEC-RAS hands to its unsteady solver for a qualified plan: the
  temporary plan HDF (`.pNN.tmp.hdf`), the `.bNN` boundary sidecar and the `.xGG` execution sidecar.
  It reads a compiled geometry cache (`.gNN.hdf`) and does not produce one.
- `fast-precompute capabilities` and `fast-precompute build` command-line tools, with exit codes
  0/1/2/3 and the JSON report schemas `fast-precompute-capabilities/v1` and
  `fast-precompute-build/v1`. Builds are staged and verified before they are published, and the
  project folder is verified to be unchanged.
- A Cargo workspace (`crates/`) on toolchain 1.99.1, edition 2024: the compiler, an HDF writer, and
  the sediment and DSS rain crates. DSS reading uses `ras-commander-fast-dss-core 0.2.0` from
  crates.io.
- Host-dependent core counts are resolved for the build host (`--host-processors`). A host whose
  count the engine cannot establish is refused rather than guessed.
- Release commands: `build`, `capabilities` and the read-only `prototype inspect`. Every other
  `prototype` subcommand writes component-only output that no qualification covers; a release build
  refuses each with `profile.unqualified` unless it was compiled with the Cargo feature
  `component-commands`. A registry table (`registry.rs`) is the one dispatch table for project and plan
  profiles, and a unit test fails when an accepted route or profile has no row in
  [docs/equivalence.md](docs/equivalence.md), or a documented key is not accepted.
- Draft replay driver: `harness/replay_rows.py` runs the 117 rows listed in
  [docs/releasing.md](docs/releasing.md#draft-replay-rows) against the downloaded binaries of a draft
  release, with abstract native-reference location ids.
- Parity harness: `harness/compare_bundle.py` compares a built bundle with a native pre-solve handoff,
  and `harness/chain_solve.py` runs an optional chained fast-unsteady solve. `compare_bundle.py`
  accepts an external HDF input whose bytes differ but whose HDF content is identical with no
  allowlist, and reports it as equivalent with the note `container_only`.
- CI on CLB self-hosted Linux and Windows runners. The release workflow builds command-line archives
  and a binary wheel per platform and stops at a draft GitHub release with `SHA256SUMS`; a separate
  manual workflow verifies the draft's assets against `SHA256SUMS` and publishes without rebuilding
  ([docs/releasing.md](docs/releasing.md)). Nothing is published to crates.io or PyPI.

### Platforms and messages

- The Linux archive and wheel are built for glibc 2.28 or newer (`cargo zigbuild` with a pinned zig).
  `scripts/check-glibc-floor.py` checks both in the wheel-smoke and release workflows.
- A geometry file whose modified time does not match the geometry HDF's Geometry Time is refused with a
  message that says so and how to fix it (copy the project with modified times preserved, or recompute
  the geometry in HEC-RAS). The refusal key stays `input.refused`.

### Geometry written by fast-preprocess 0.2.0

- The plain route admits a geometry HDF written by fast-preprocess 0.2.0 when its content equals the
  profile's pinned native cache after ignoring the root attribute `ras-commander Producer` and the stamps
  the profile already masks. The attribute is never evidence; content decides. The build report records
  `geometry_source` (`fast-preprocess` or `native`).
- Measured for six 1D plans (ContExp p01, p03, p04; ModPulsRoutingTes p03, p06; HagerLatWeir p07,
  `bitwise`) and Bald Eagle p18 (equivalent except eight listed time stamps: four names on each of two
  areas). Measured with the published fast-preprocess v0.2.0 (`87e5fec5`). Every other case
  that was run is refused; the frozen-geometry ledger route refuses all fast-preprocess files. See
  [docs/equivalence.md](docs/equivalence.md#geometry-written-by-fast-preprocess-020).
- `compare_bundle.py --build-report` allows the four per-area attributes only for a build reported as
  `fast-preprocess`.
- A geometry cache that does not match its profile reports `input.fingerprint`, as the documentation
  states.

### What is qualified

Qualification is per project, plan, HEC-RAS version, input revision and geometry cache. See
[docs/equivalence.md](docs/equivalence.md) for each model and plan, its tier and the SHA-256 of its
retained receipt, and [docs/validation.md](docs/validation.md) for the criteria.

- HEC-RAS 7.0.2 example archive: 92 registered unsteady plans compared against archived native
  handoffs (90 of 92 pass; the two that are not equivalent are BaldEagleCrkMulti2D p03 and p06 on the 8-core
  archived reference, which are refused with `input.fingerprint` because the stock g09 geometry cache is not
  the qualified one), and the 11 BaldEagleCrkMulti2D stock plans against one-core native captures
  (11 of 11 equivalent on Windows, p06 bitwise; on Linux, p06 is equivalent except two listed precipitation
  weight datasets, `Cell Weights` 1 value, largest difference 1.16e-10, and `Face Weights` 2 values, 5.8e-11,
  and the Linux replay reports that row as `different`, the expected Linux result).
- Klawitter p01 (DSS7, pipes); USGS ScienceBase Rio Toro Negro Lower p08 (1D restart) and Upper
  p05 (user-curve inline gate, one one-core capture).
- Prototype regression cases at HEC-RAS 7.0.1, not requalified at 7.0.2: USGS Siletz River p08 and
  one field-scale case listed in [docs/equivalence.md](docs/equivalence.md).
- Model-specific routes: one-core time-series inline gates with loss coefficients, one-core Modified
  Puls routing, ledger-pinned frozen geometry, and admission of a geometry cache with its HEC-RAS
  timestamp stamps masked, for nine rows.
- FEMA eBFE Amite WA3 p01 (profile `wa3-7.0.2-dss6`: same-area 2D, diffusion wave, plain same-mesh
  weirs, DSS6 precipitation excess; HEC-RAS 7.0.2, one core). Equivalent under the default allowlist
  against one native pre-solve capture: 130 datasets, `.b01` and `.x01` byte-identical, external DSS copy
  equivalent. A single witness with no control run, so the row is not credited as a multi-input
  qualification. Evidence SHA-256 `46ecd8bb48e11146c44a7344fca6795b0b4f6f165c71a922ce46b2b8ee2f91a6`
  ([docs/equivalence.md](docs/equivalence.md)). The route needs `--cores 1 --frozen-geometry-ledger` with
  the fast-preprocess 0.2.0 ledger. The WA3 crest end rule and the roughness slot count (71) are
  assumptions, single-capture constants from native HEC-RAS 7.0.2 outputs, until they are
  derived from native behaviour
  ([docs/known-gaps.md](docs/known-gaps.md#amite-wa3-p01-same-area-2d-702)).
- Same-area 2D plans: the metadata check admits the HEC-RAS 6.x turbulence block of a diffusion-wave
  plan (`UNET D2 Equation=0`, `UNET D2 Turbulence Formulation=None` and the three eddy values set) and
  records the raw plan-text values in `build-receipt.json` as `plan_text_turbulence`, classified
  `ignored: DW + formulation None`. The values are never folded into a numeric: the plan HDF carries
  `2D Turbulence Formulation=None` and the three mixing coefficients `0.0`, as native results do for the
  same text. The 6.x form, and the claim that the solver ignores the plan-text eddy values, are
  assumptions: no HEC-RAS comparison carries a 6.x block (the `None` and `0.0` values are confirmed for
  plans without eddy values by the WA2 and WA3 comparisons). The attribute-level evidence has no retained
  receipt hash and is `unmeasured`. Builds of plans
  without the block are byte-identical to before.

- Ether Hollow p01 (HEC-RAS 7.0.1 and 7.0.2) has rows in [docs/equivalence.md](docs/equivalence.md) with their
  retained receipt hashes. The pins are CLB's own build and differ from the public RAS Commander notebook
  and its template, which the row makes no claim about.

### Removed

- The FixedBedSed sediment profiles and the `fixedbed-inline-hdf` route (`fixedbed_inline.rs`,
  `fixedbed_sediment.rs`). No receipt covered them. The README and validation record now count one
  sediment case.

### What is refused

`capabilities` and `build` exit 3 and write nothing for a project or plan without a qualified profile,
for any input that differs from the fingerprinted revision, for steady and quasi-unsteady plans, for
DSS-dependent plans in a build without DSS support, and for a host whose processor count cannot be
established. A diffusion-wave plan whose turbulence formulation is not `None`, whose equation set is not
`0`, or whose turbulence block is partial or unparsable is refused with the key and value
(`plan.turbulence_formulation`, `plan.equation_set`, `plan.turbulence_block`). Refusals are listed per model in [docs/equivalence.md](docs/equivalence.md). The
limits that the release accepts are in [docs/known-gaps.md](docs/known-gaps.md).

### Documentation

README, usage, validation, equivalence, known gaps, and the per-plan stock record.

