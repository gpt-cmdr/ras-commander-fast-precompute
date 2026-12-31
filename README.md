# ras-commander-fast-precompute

<p align="center"><img src="docs/images/logo/ras-commander-fast-precompute_logo.svg" alt="RAS Commander Fast-Precompute: Experimental Rust Plan Pre-Compute Engine (Opt-In)" width="450"></p>

![status: experimental](https://img.shields.io/badge/status-experimental-orange)
![mode: opt-in only](https://img.shields.io/badge/mode-opt--in%20only-blue)
![license: MIT](https://img.shields.io/badge/license-MIT-green)

> **Experimental · Opt-In Only · Not for Regulatory Use.** This engine is not HEC-RAS, is not
> affiliated with or endorsed by HEC/USACE, and is strictly **opt-in** — native HEC-RAS remains the
> default in [RAS Commander](https://rascommander.info/ras/native-engine/#precompute-engine).
> Unqualified plans or unverified inputs are refused before anything is written. Compare every
> bundle and downstream solve against native HEC-RAS (for example with `RasValidate.compare_engines`
> grading **L1**, **L2**, **L3**, or other parity outcomes) so engineers can determine whether the
> outputs fit their **research and non-regulatory** uses. Floodplain studies, permits, and
> regulatory submittals must use official HEC-RAS.

A Rust reproduction of the HEC-RAS "Completing Geometry, Flow and Plan" step for qualified unsteady
plans. For a supported plan it writes the same pre-solve bundle that HEC-RAS hands to its unsteady
solver: the temporary plan HDF (`.pNN.tmp.hdf`), the `.bNN` boundary sidecar and the `.xGG`
execution sidecar. Plans that are not qualified are refused, never approximated.

It is one of the RAS Commander engines:
[fast-preprocess](https://github.com/gpt-cmdr/ras-commander-fast-preprocess) produces geometry,
this engine produces the plan pre-compute bundle, and
[fast-unsteady](https://github.com/gpt-cmdr/ras-commander-fast-unsteady) runs the solve.

```text
fast-precompute capabilities Project.p01           # exit 3 and a reason if refused
fast-precompute build Project.p01 --out NEW_DIR    # writes the bundle atomically
```

See the [documentation site](https://rascommander.info/fastprecompute/) and
[docs/usage.md](docs/usage.md) for options, report schemas and exit codes.

## HEC-RAS 6.6 Legacy Model Support

The 6.6 route reads a geometry labelled `HEC-RAS 6.6 September 2024`, an English-unit
project, the plan and unsteady flow text, and any active DSS dependencies. Use the
one-core revisions listed in [validation](docs/validation.md#hec-ras-66-legacy-model-support).
The project must contain a complete `.gNN.hdf`. The qualified cold outputs from
[fast-preprocess](https://github.com/gpt-cmdr/ras-commander-fast-preprocess)
can supply that geometry. No pre-existing temporary plan HDF or solver sidecar is needed.

```text
fast-precompute capabilities path/to/BaldEagleDamBrk.p19 --cores 1
fast-precompute build path/to/BaldEagleDamBrk.p19 --cores 1 --out new-bundle
```

The bundle contains `.pNN.tmp.hdf`, `.bNN`, `.xGG`, the plan text, required DSS files
and a build receipt. The destination must be outside the project. The runtime path
embedded in the boundary file defaults to the absolute project path on Windows. When
targeting a separate Windows runtime, set `FAST_PRECOMPUTE_66_PROJECT_FILENAME` to its
absolute Windows `.prj` path with the same basename. This selects only a serialized
path. The producer reads inputs from the supplied project.

Admission checks the release, named plan and geometry, source revisions and exported
geometry content. This is a limited one-core 2D route. 6.3 and 6.4.1 are refused.
Bald Eagle p06, p18 and p19, Chippewa p02 and both Amite plans passed strict pre-solve
comparison on matched geometry. MIDG02 and UPGU3 have **partial parity**. The two
Texas plans differ in eight of 10,183,452 DSS7 precipitation weights across the two
models, each by one float32 step. Both CLI reports flag this under
`geometry_route.admission.validation_limit`. A successful build does not qualify a
downstream solve.

## General 2D route

`--general-2d` builds plans that have no qualified profile, when every feature they use is supported: one 2D
diffusion-wave area, inline flow hydrographs, normal-depth or stage outlets, and geometry compiled by
HEC-RAS 7.0.2 or 6.6.

```text
fast-precompute build Project.p01 --general-2d --out NEW_DIR
```

It checks every text record and every compiled table, and refuses by name anything it does not know. Six
native bundles of one model match exactly. That does not qualify other models. See
[usage](docs/usage.md#general-2d-route) and [known gaps](docs/known-gaps.md#general-2d-route).

## General 1D route

`--general-1d` builds HEC-RAS 6.6 1D finite-difference unsteady plans that have no qualified profile, when every
feature they use is supported: storage areas and their connections, lateral and inline structures, bridges,
culverts, multiple openings and junctions.

```text
fast-precompute build Project.p01 --general-1d --out NEW_DIR
```

It reads the geometry that HEC-RAS 6.6 compiled, checks it against the geometry text, and refuses by name anything
it does not know. 18 of 19 supported plans of the HEC-RAS 6.6 example projects match their native bundles
exactly; the other differs in the last digit of one elevation. That does not qualify other models. See
[usage](docs/usage.md#general-1d-route), [validation](docs/validation.md#general-1d-route) and
[known gaps](docs/known-gaps.md#general-1d-route).

## What is qualified

In the 7.x release table below, a plan is supported only when its project, plan number and every fingerprinted input revision match
a qualified profile, and its compiled geometry cache (`.gNN.hdf`) is the qualified, native-refreshed
cache. "Bitwise" means every compared HDF dataset, attribute, encoding and layout matched a strict
native pre-solve handoff, and both sidecars were byte-identical, apart from three documented
volatile attributes. Details and citations are in [docs/validation.md](docs/validation.md).

| Scope | HEC-RAS | Result | Notes |
| --- | --- | --- | --- |
| Official example archive, all 92 registered unsteady plans (1D, 2D, coupled, pipes, sediment, rules, breaches, DSS6) | 7.0.2 | 90 of 92 pass: 88 bitwise, 2 equivalent under a scoped allowlist. The other two, BaldEagleCrkMulti2D p03 and p06 on the 8-core archived reference, are not claimed: both are refused with `input.fingerprint` because the stock g09 geometry cache in the example archive is not the qualified one (see the next row for their one-core results) | Archived references were captured at 8 cores. [Per-plan record](docs/stock-702-plans.md). Receipt SHA-256 in the [evidence index](docs/equivalence.md#evidence-index) |
| BaldEagleCrkMulti2D stock plans p01–p06, p13, p15, p17–p19 | 7.0.2, one core | 11 of 11 equivalent on Windows; p06 is bitwise on Windows. On Linux, the other 10 are the same and p06 is equivalent except two listed precipitation-weight datasets: `Cell Weights` (1 value, largest difference 1.16e-10) and `Face Weights` (2 values, largest difference 5.8e-11) under `/Event Conditions/Meteorology/Precipitation/2D Flow Areas/BaldEagleCr/`. The Linux replay reports the p06 row as `different`; that is the expected Linux result | Release gate. Other plans pending. Replay `compare.json` hashes in [docs/equivalence.md](docs/equivalence.md#hec-example-projects-hec-ras-702) |
| Klawitter p01 (DSS7, pipes) | 7.0.2 | Bitwise (152 datasets) | HEC Klawitter 2D tutorial project (HEC download) |
| USGS ScienceBase Toro Negro Lower p08 (1D restart) | 7.0.2 | Bitwise (80 datasets, sidecars, restart) | Plan as consumed by the native capture. 8 cores |
| USGS ScienceBase Siletz River p08 | 7.0.1 | Bitwise (105 datasets) | Regression case. Not requalified at 7.0.2 |

<!-- ebfe-rows:start -->
| FEMA eBFE model | HEC-RAS | Result | Notes |
| --- | --- | --- | --- |
| Amite WA2 p01 | 7.0.1 | Bitwise (114 datasets) | Regression case. Not requalified at 7.0.2 |
| Amite WA3 p01 | 7.0.2, one core | Equivalent under the default allowlist (130 datasets; `.b01` and `.x01` byte-identical) | Single witness, no controls |
<!-- ebfe-rows:end -->

HEC example projects are real models, so these comparisons are qualification evidence for exactly
those inputs. They do not show that other projects will build. Each model and plan, its tier and the
SHA-256 of its retained receipt are in [docs/equivalence.md](docs/equivalence.md). A row without a
retained receipt reads `unmeasured`.

## What is refused

`capabilities` and `build` exit with code 3 and write nothing for:

- Any project or plan without a qualified profile (`profile.unqualified`), unless `--general-2d` or `--general-1d`
  is given and every feature is supported (`general_2d.feature`, `general_1d.*`).
- A qualified plan whose plan, flow, geometry text, geometry cache, project file or DSS input
  differs from the fingerprinted revision (`input.fingerprint`, `input.revision`). This includes
  the distributed caches that ship in the example archive where they differ from the qualified
  cache.
- DSS-dependent plans in a build without DSS support (`build.dss_feature`).
- Steady (`.fNN`) and quasi-unsteady (`.qNN`) plans.
- Field and partial cases with component-only evidence: LWI West Fork and Upper
  Calcasieu, one sediment case, Cayuga Inlet and others. See
  [docs/validation.md](docs/validation.md#partial-and-unqualified-cases).

The engine does not produce geometry caches, does not run the solver and does not use HEC-RAS
executables. Gaps are listed in [docs/known-gaps.md](docs/known-gaps.md).

## Platforms

- **Windows** x86_64.
- **Linux** x86_64: glibc 2.28 or newer (archive and wheel). Both are built against glibc 2.28 through
  zig, and CI and the release workflow fail a build whose binaries need a newer glibc
  (`scripts/check-glibc-floor.py`).

## How rules were established

Each rule group is listed with what confirms it.

- **2D diffusion-wave eddy viscosity.** The `None` and `0.0` values this rule writes are
  confirmed by two HEC-RAS comparisons (WA2 `54decaff…`, WA3 `46ecd8bb…`). Its 6.x form, and the claim
  that the solver ignores the plan-text eddy values, have no HEC-RAS comparison and are **assumptions**.
- **Native HEC-RAS 7.0.2 outputs**, from pre-solve handoffs captured by stopping the run and from
  completed runs: the WA3 crest end rule, the roughness slot count (71), the host
  core clamp, the edit-stamp clamp and the gate-curve layouts. The crest end rule and slot 71 are
  single-capture constants and are **assumptions**.
- **No recorded origin:** the Bald Eagle p06 quadrilateral weight inversion has no recorded origin. It is
  confirmed by a bitwise HEC-RAS comparison on Windows (the one-core p06 row). On Linux the same rule differs
  from native at rounding level in two weight datasets.

A rule that no HEC-RAS comparison confirms is marked as an assumption. See
[docs/validation.md](docs/validation.md#how-rules-were-established). Nothing here implies permission,
review or endorsement by HEC.

## Status

Version 0.1.0. Nothing is published to crates.io or PyPI. See [CHANGELOG.md](CHANGELOG.md).

Reads geometry HDF files from HEC-RAS 7.0.2. A geometry HDF written by fast-preprocess 0.2.0 is
accepted only for the seven plans measured in
[docs/equivalence.md](docs/equivalence.md#geometry-written-by-fast-preprocess-020) (six 1D plans and Bald
Eagle p18 with a mesh extracted from the native geometry); every other fast-preprocess geometry is
refused, and the frozen-geometry ledger route refuses all of them.

## License

MIT. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). This is an
independent open-source project. It is not affiliated with or endorsed by the U.S. Army Corps of
Engineers Hydrologic Engineering Center.

If you use it in published work, please cite RAS Commander: https://rascommander.info/ras/cite/
