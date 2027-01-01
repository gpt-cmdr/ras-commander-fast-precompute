# Known gaps

This page lists what the engine does not do yet and where the build falls short of the sibling
engines. A gap that blocked a public release was marked **(release)**. The 0.1.0 release accepts
each of them as a known limitation, now marked **(accepted limitation, 0.1.0)**. The work that
remains is listed under [Open after 0.1.0](#open-after-010). Per-model status is in
[equivalence.md](equivalence.md).

## HEC-RAS 6.6 Legacy Model Support

- Qualification is limited to named one-core English-unit plans with the full September
  2024 geometry banner and pinned authored inputs. A version label alone does not admit a
  different simulation window, boundary, mesh, DSS file, active breach or sediment plan.
  Stock multi-core plans can have different fingerprints from the tested variants.
- The legacy route accepts an existing geometry or a qualified cold geometry produced by
  fast-preprocess. The new 6.6 fingerprint binds all numeric datasets, fill values, shapes,
  attribute types, projection and source paths. It removes the fast-preprocess producer
  marker and normalizes recognized processing and layer dates only for admission.
  The emitted geometry retains the verified producer marker, dates and paths. The parity harness still
  reports differences outside its existing allowlist.
- The Amite and Texas cases rely on existing mesh and connection records. Their
  results do not establish a regional workflow from a completely new mesh. A successful
  pre-solve comparison also does not establish solver parity. Same-area connections in
  the two Amite projects still need explicit unqualified feature settings in fast-unsteady.
- Use the default DSS-enabled build for Bald Eagle p06 and all four regional plans.
  The second Amite project has ten inline inflows. Its inactive DSS paths are ignored, while its single
  active DSS6 rainfall source is required. The Texas profiles use DSS7 precipitation.
  UPGU3 also reads the active half-hourly DSS discharge in cubic feet per second.
  The Windows comparisons found eight one-ULP differences in the two cases' 10,183,452
  precipitation interpolation weights. Six values differ in MIDG02 and two in UPGU3.
  Both remain partial matches. Do not rely on them for bitwise reproduction.
- The 6.6 parity target is a RAS Commander capture under Wine. A separate
  Windows p06 run with the cold geometry preserved all hydraulic tables, but changed
  one polygon ordinate by one binary64 step. The host used local layer dates and
  different negative-station text in the execution file. See the [qualification
  records](validation.md#hec-ras-66-legacy-model-support) before moving between hosts.
- On this pinned route, no 6.6 support is asserted for 1D reaches (see the
  [general 1D route](#general-1d-route)), pipe networks, sediment transport or
  unlisted structures. The 7.x admission paths and comparison tolerances are unchanged.

## Scope

- **Profile-pinned builds (accepted limitation, 0.1.0).** Each supported plan is matched by project filename and plan
  number to a profile. The profile then checks the plan identity and the SHA-256 fingerprints of its
  inputs. Any other input revision is refused. The exceptions are the
  [general 2D route](#general-2d-route) and the [general 1D route](#general-1d-route), which are opt-in.
- **No geometry cache production (accepted limitation, 0.1.0).** Every build reads an existing, qualified,
  native-refreshed compiled geometry (`.gNN.hdf`). Cold geometry preprocessing belongs to
  [ras-commander-fast-preprocess](https://github.com/gpt-cmdr/ras-commander-fast-preprocess). A geometry
  written by fast-preprocess 0.2.0 is accepted on the plain route only, for the seven rows in
  [equivalence.md](equivalence.md#geometry-written-by-fast-preprocess-020); the other cases that were run
  are refused. The frozen-geometry ledger route refuses fast-preprocess files and is not extended to them.
  2D `build-hdf` takes a mesh HDF as input (`--mesh-hdf`); the 2D evidence used a mesh extracted from the
  native compiled geometry, and a mesh from another tool has not been shown to work (fast-mesh 0.1.1 was
  refused by `build-hdf` on its file version; that row is unmeasured, and it is not a 0.1.0 item).
- **One-core references (accepted limitation, 0.1.0).** The release gate needs one-core native references. 11 of the 92
  stock plans have them (the BaldEagleCrkMulti2D stock plans); the other 81 are compared against
  archived 8-core handoffs. The 11 one-core rows were replayed on both platforms: 11 of 11 equivalent on
  Windows with p06 bitwise; on Linux p06 is equivalent except two listed precipitation-weight datasets (see [BaldEagleCrkMulti2D](#baldeaglecrkmulti2d)). See
  [validation.md](validation.md#one-core-release-gate).
- **HEC-RAS 7.0.2 only for stock.** The 7.0.1 profiles remain as regression cases. Other
  HEC-RAS versions are refused.
- **Unsteady plans only.** Steady (`.fNN`) and quasi-unsteady (`.qNN`) plans are refused.
- **Encroached geometry.** UnsteadyEncroachment p03 relies on an externally captured
  plan-conditioned geometry image and does not generate the encroached tables itself.
- **Independent geometry refresh.** A fresh native refresh of Bald Eagle g09 reorders land-cover
  `Internal Cells` rows. Exactness holds only against the handoff that shares the qualified cache.
- **Toro Negro Upper p05 rests on one one-core capture.** The compiler builds the plan's `.b05`,
  `.x01` and event HDF from the model text and unit-tested rules, and its pins come from a single
  strict one-core 7.0.2 pre-solve capture (a 16-logical-processor host, `--host-processors 1`). The
  bundle matches that capture exactly under `DEFAULT_ALLOWLIST`. No second capture, no control
  rejections and no host-count variants exist, and the plan's gate Wd/H print order is unresolvable
  because both values are 10.
- **Toro Negro p08 core count.** The Toro Negro Lower p08 reference was captured with automatic
  core resolution (8 cores), not one core. It needs a one-core capture to meet the release gate.

## General 2D route

`--general-2d` ([usage](usage.md#general-2d-route)) checks features instead of pinned inputs. Its evidence
is six native bundles of one model, so these limits apply:

- **One model.** Every capture is of the same model and terrain. Other models build when they pass the
  checks, but none has been compared with native HEC-RAS. Compare yours before you rely on it.
- **Core counts.** The six captures used automatic cards on an 8-processor host. The automatic rule itself
  is observed at 4 and 8 processors ([below](#host-dependent-core-counts)); `cores.native_evidence` in the
  receipt is false for any other count. Explicit cards and `--cores` have no capture on this route. HEC-RAS clamps
  a card above the host count; this route refuses it, so that the plan text and the HDF always agree.
- **Outlets.** A model with several stage outlets, or with a stage and a normal-depth outlet together, is
  refused. So is a second `Friction Slope` field other than `0`. Several normal-depth outlets are
  accepted, but the captures have one.
- **Varying stage in 7.0.2** is refused. The 7.0.2 capture has a constant stage. HEC-RAS 6.6 has been observed
  with a varying one, which does not show what 7.0.2 writes.
- **Roughness outside a calibration region** is not verified against the land cover layer, only required to be
  finite and positive. The same holds for the roughness in the face tables. A stale value there is not detected.
- **Boundary lines drawn far from the perimeter** are refused, even where HEC-RAS would bind them. The captures
  have external lines within about 1 ft of the perimeter.
- **Internal lines that clip a cell corner** between their ends are refused if the compiled face chain passes that
  corner without a face of the cell. HEC-RAS writes such chains for some lines: 5 of 220 random lines in the
  [internal-line test](validation.md#general-2d-route). The route cannot tell them from a chain that belongs elsewhere.
  The same test found three more native lines that are refused: one whose chain uses a face
  twice, and two whose cell stations overlap where the line leaves a cell and enters it again.
- **What the face-chain check of an internal line shows.** The chain is a connected path beside the listed cells, from
  one end of the line to the other. It is not shown to be the one path that HEC-RAS would choose. fast-unsteady does
  not use it for the inflow: it divides the flow by the station lengths in `Internal Cells`, which are checked exactly.
  A chain that stops level with the end of the line cannot stop far from it, because each of its faces borders a listed
  cell and those cells cover the line and nothing else.
- **Flow area between two rows of a face table** is not limited, because native tables are thinned and some steps
  gain more than the length of the face allows. Each row is limited on its own.
- **Property tables dated in UTC.** `ras-preprocess build-hdf` writes `Property Tables Last Computed` in UTC, but
  the mesh date of the geometry text is local. East of UTC, a geometry compiled within that offset of its mesh
  edit looks older than its mesh and is refused.
- **`Use Initial Stage=0` in 7.0.2** is refused, because no 7.0.2 run has shown what it becomes. In 6.6 it is
  accepted on a recorded observation, without a retained capture.
- **Boundary lines that cover one face** are refused. The captures show how partial first and last faces
  are written, but not a line inside one face.
- **Roughness outside the calibration region** comes from a land-cover raster that this engine does not
  read. Those cell values are checked to be finite and positive only.
- **Override tables** (`LCMann Table` rows, infiltration and percent-impervious overrides), multiple
  Manning's n per face, composite roughness, refinement regions, structures, 2D bridges, pumps, 1D reaches
  and pipes are refused.
- **Not in the feature set:** DSS or gridded inputs, precipitation, wind, restart files, sediment, water
  quality, non-Newtonian flow, turbulence, the shallow water equations, several 2D areas and SI units.
- **Native geometry without a land cover layer** is refused. HEC-RAS then writes no `Property Tables LC Hash`, which
  this route requires.
- **Order of the 2D area records.** They must come in the order that HEC-RAS 6.3.1 and 7.0.2 write them. Geometry text
  with `2D Face Min Length Ratio=` before `2D Face Area Laminar Depth=`, or with `2D Composite LC=`, is refused.
- **Geometry from fast-preprocess** is held to the same checks as native geometry. One model was built
  from text only, with fast-mesh 0.2.0 and fast-preprocess 0.3.0. Its geometry differs from the native file, so the
  bundle does too. Internal boundary lines have not been tested in such a file.
- **Linux.** No native capture was made on Linux. The compiler writes the same tables on both systems.
- A successful build does not qualify the solve.

## General 1D route

`--general-1d` ([usage](usage.md#general-1d-route)) checks features instead of pinned inputs. Its evidence is 19
plans of the HEC-RAS 6.6 example projects, so these limits apply:

- **Example projects only.** Other models build when they pass the checks, but none has published evidence. Compare
  yours before you rely on it.
- **HEC-RAS 6.6 only.** A geometry compiled by any other release is refused. Compile it again in 6.6.
- **One core.** Every capture set the 1D core card to 1. An automatic card (`0`) and other counts are written as they stand
  in the plan, without a capture.
- **Last digits of bridge outlines.** Where a deck, pier or abutment crosses the ground, HEC-RAS computes a station or an
  elevation, and this route computes it again. The last printed digit can differ. It does in one line of the 19 plans.
- **Settings that are not compared with the text.** The most used settings are
  ([list](usage.md#general-1d-route)). The others are read from the compiled geometry only: Manning's n by elevation, minor losses, the
  permanent switch of ineffective areas, hydraulic table settings, piers, abutments, bridge method coefficients,
  culvert inverts and stations, orifice coefficients of gates, storage area outlines, and all settings of storage area connections. If you edit one of these in
  the text and do not run the geometry preprocessor again, the old value is written and nothing is refused.
- **Multiple openings** whose stations cut through the ground or the deck, so that neither end of the opening lies between
  them, are refused as having no opening.
- **Geometry from fast-preprocess** has not been compared on this route.
- **Refused structures.** Pump stations, breaches, culverts and pilot flows in inline structures, gates in storage area connections,
  lateral structures to another reach or to a 2D area, overflow gates, user gate curves, Hager's equation, user-defined headwater or
  tailwater stations, WSPRO, pier debris, ice cover, blocked culverts, culverts
  that are neither circular nor box, bank stations inside a bridge, and a bridge where only
  some piers widen upwards.
- **Refused flow data.** Rules, elevation-controlled and navigation dam gates, gate openings from DSS, observed internal
  stages and flows, ungaged inflow, DSS 6 files, DSS stages, DSS records with missing values, and a hot start from a
  restart file.
- **Refused plan settings.** Adaptive time steps, restart output, flow roughness factors, encroachments, junction losses, Modified
  Puls routing, the finite volume solver, and a window over 194 days, for which native uses another layout.
- **Junctions** other than a confluence or a split of three reaches, those with the momentum method, and those with a
  tributary angle.
- **Text with NUL characters.** HEC-RAS saves some flow files with them, and reads them back. This route refuses them.

## Eddy viscosity and turbulence in same-area diffusion-wave plans

The same-area profiles admit two plan-text forms for the 2D turbulence block and refuse the rest.

| Plan text (`UNET D2 Equation=0`) | Result |
|---|---|
| No formulation key; eddy values absent or empty (the 5.x form, WA2, WA3) | admitted; nothing recorded |
| `Turbulence Formulation=None` with `Eddy Viscosity`, `Transverse Eddy Viscosity` and `Smagorinsky Mixing` all set and numeric (the 6.x form) | admitted; raw text recorded in the receipt as `plan_text_turbulence`, `ignored: DW + formulation None` |
| Any other formulation | refused (`plan.turbulence_formulation`) |
| `Equation` other than `0` | refused (`plan.equation_set`) |
| Some of the four keys set, or a value that is not a finite non-negative number | refused (`plan.turbulence_block`) |

What a HEC-RAS comparison confirms and what it does not (see
[validation.md](validation.md#how-rules-were-established)):

- **Confirmed:** the written values, `2D Turbulence Formulation=None` and the three mixing coefficients
  `0.0`, for plans without eddy values in the plan text (WA2 comparison `54decaff…`, WA3 comparison
  `46ecd8bb…`, both in the [evidence index](equivalence.md#evidence-index)).
- **Assumption:** the 6.x form (the second table row). No HEC-RAS comparison carries a 6.x block.
- **Assumption:** that the solver ignores the plan-text eddy values, so a `0.3`/`0.1`/`0.05` text maps to
  the same attributes. No HEC-RAS comparison shows it.

Qualification is level 1: the plan HDF attributes were compared against native results, and no solve was
run for this change. A read-only `h5py` inspection of native references shows the four attributes as
1-element arrays in HEC-RAS 7.0.1 (WA2 handoff) and 7.0.2 diffusion-wave results: `2D Turbulence
Formulation` a 4-byte ASCII string `None`, and the three `2D ... Mixing Coefficient` attributes
float32 `0.0` (6.4.1 and 6.6 results have the same type and shape, in a null-padded string). Earlier
inspections found the same `None` and `0.0` in 6.3.1 to 7.0.2 native results whose plan text held `0.3`,
`0.1` and `0.05` with formulation `None`. These inspections have no retained receipt hash in this
repository, so they are **unmeasured** as receipts. The compiler writes the same encoding for every plan,
so the WA2 bundle comparison against the native handoff (equivalent, byte-identical to the base build)
covers the type and shape; its hash is in the [evidence index](equivalence.md#evidence-index).

Open items:

- **Native A/B pair.** A native diffusion-wave pair with the 6.x block and with an empty eddy value would
  turn "inferred ignored" into "measured" for the `.x##` flag line 8 and for `.tmp.hdf`. Not run.
- **Other 7.0.x forms.** A 7.0.x plan with `Eddy Viscosity=0`, `Transverse Eddy Viscosity=0` and an empty
  `Smagorinsky Mixing`, and no formulation key, is a partial block and is refused.
- **Diffusion wave with a non-`None` formulation.** Refused; one native 6.5 sample recorded `None`
  for text that said `Non-Conservative (original)`, which is not enough to admit it.
- **Unclassified 6.x keys.** `PARDISO`, time slicing and Froude reduction keys are unchanged: still
  refused or unclassified.

## Amite WA3 p01 (same-area 2D, 7.0.2)

The `wa3-7.0.2-dss6` profile is pinned to one strict one-core 7.0.2 pre-solve capture of WA3 p01
(host `win702-b`, 16 logical processors, `1D Cores` 1, `2D Cores (per mesh)` 1). Against that capture
`p01.tmp.hdf` (130 datasets) is equivalent under the default allowlist with no container-only
difference, and `.b01` and `.x01` are byte-identical (see [validation.md](validation.md)). The profile
admits only the pinned inputs, a frozen-geometry ledger revision listed in `QUALIFIED_LEDGER_SHA256S`
and the capture's geometry carrier. It is one witness, not a multi-input qualification. Resolved and
open items:

- **Frozen-geometry ledger row.** The fast-preprocess 0.2.0 stock 7.0.2 ledger carries
  the row `eBFE/Amite_WA3/Amite_WA3.prj/g01` (`hec_ras_version` `7.0.2`, source host
  `win702-b`, geometry `60aaf1e6…c6c1`). The ledger revision's SHA-256 (`9207e4be…d3c6`) is in
  `QUALIFIED_LEDGER_SHA256S`, and the compiled geometry fingerprint check stays in force. A ledger
  with a different SHA-256 is refused with `frozen geometry pin: unrecognized ledger SHA-256`. Earlier
  ledger revisions are no longer accepted: they name source hosts that the admission check no longer
  recognizes. The pinned ledger is the one merged into fast-preprocess `main`
  (`3131c36`).
- **One witness.** The pins rest on a single capture with no control runs. The capture's plan differs
  from the plan staged for the earlier native comparison in one `Write Detailed` line, and the
  profile pins the capture's consumed plan only. The native handoff of the earlier plan has
  byte-identical sidecars, so the line does not reach the pre-solve bundle.
- **Capture project text (resolved).** The profile's project pin is the roster-trimmed `.prj` that the
  capture consumed (`db812ff1…9a78`). It replaces the earlier set B project text, which phase B had to
  use because the consumed file was not staged.
- **Roughness slot count (assumption; single-capture constant).** The execution header carries a roughness slot
  count of 71 for this input. It is not derived from a rule; the rule `11 + 5 x LCMann rows` fits only
  the two observed models. It is a constant taken from one capture, and stays one until it is derived
  from native behaviour.
- **Crest row rule at the compiled weir range.** Observed on the capture's 17 connections: a start
  below the first authored station adds one row holding the first elevation, and a start on it adds
  none; an end beyond the last authored station adds one row holding the last elevation; an end on the
  last authored station repeats the last row when the authored elevation rises into it (2 connections)
  and adds none when it falls (1 connection). The rising/falling split rests on those three
  connections. A level last step, a start inside the authored range and an end before the last
  authored station are refused. This end rule is a single-capture constant until it is derived from
  native behaviour.
- **Crest raise.** HEC-RAS 7.0.2 raises the effective crest of some same-mesh weirs at run time. The
  pre-solve handoff carries the authored crests (the `.x01` is byte-identical to the capture), so no
  compile rule exists or is needed; the raised value belongs to the solver outputs.
- **Boundary line with no stored external faces.** A normal-depth line with no stored external-face
  rows is bound by walking the perimeter faces between the two faces nearest its end points, in the
  direction whose length matches the line's polyline (2% tolerance). One line in the capture needed
  it, and the result matches native bitwise. Any ambiguity (a tied nearest face, an open perimeter,
  no unique matching direction) refuses.
- **Negative weir stations.** Native writes the seven-significant-digit decimal, trimmed of trailing
  zeros, truncated to the eight-column field, and rounds exact decimal ties away from zero.
  `station_text_702` carries the rule; it is verified on the capture's 32 negative stations.
- **Interior-start crests.** No connection of the capture starts inside its authored range; the case
  is refused rather than clipped.
- **Other 7.0.2 carriers.** The geometry carrier is pinned by payload fingerprint. A native-refreshed
  carrier of the same geometry fingerprints differently and is refused.

## BaldEagleCrkMulti2D

The pre-compute stage covers every feature in all 11 stock plans. No plan is refused for a missing
feature (see [validation.md](validation.md#baldeaglecrkmulti2d-first-level-release-bar)). What
remains for the release bar:

- **Linux p06 rounding.** The 11 one-core rows are in the replay manifest. On the Windows CI binary all 11
  are equivalent and p06 is bitwise. On the Linux binary p06 differs in two precipitation weight datasets at
  rounding level (1 and 2 values, largest difference 1.16e-10 and 5.8e-11, in `Cell Weights` and
  `Face Weights`), a platform effect on Linux; the Linux replay reports that row as `different`, the
  expected Linux result. The
  8-core stock rows for p03 and p06 are refused (`input.fingerprint`) because the stock g09 geometry
  cache is not the qualified one; they are the two plans not counted in the stock "90 of 92". The replay
  `compare.json` hashes are in [equivalence.md](equivalence.md).
- **p06 precipitation weights (no recorded origin; Linux rounding).** The engine computes the Bald Eagle
  p06 precipitation weights by a quadrilateral coordinate inversion (`grid_weights.rs`). That rule has
  no recorded origin. It is confirmed by a bitwise HEC-RAS comparison on Windows (the one-core p06 row).
  On Linux the same rule differs from native at rounding level in the two weight datasets above, and the
  Linux replay reports that row as `different`; that is the expected Linux result.
- **Cold geometry.** All 11 plans need the qualified native-refreshed caches (g01, g03, g06, g08,
  g09, g10, g11, g12, g13). The stock g01 cache lacks solver-node and weir tables, and the stock g09
  cache differs by hash, so both are refused. The fast-preprocess chain was measured for Bald Eagle p02,
  p03, p04, p06 and p19 and is refused for each (see
  [equivalence.md](equivalence.md#geometry-written-by-fast-preprocess-020)); the one-core replay of the 11
  plans was not run on fast-preprocess geometry.
- **g09 independent refresh.** A fresh native refresh of g09 reorders 259 (p03) or 296 (p06)
  land-cover `Internal Cells` rows. That geometry route must be qualified before a fresh-refresh
  comparison can pass.
- **Solver stage.** The solve side of the bar (breach routing, coupled storage rows, 2D bridge
  openings and others) is tracked in the fast-unsteady BaldEagle equivalence matrix, not here.

## Interface

- **One refusal reason per run.** The compiler stops at the first guard that fails. `capabilities`
  therefore reports one refused feature with its one-line reason, not every unsupported feature in
  the plan. Refusal keys are derived from the compiler message (`profile.unqualified`,
  `profile.pending_native`, `profile.capture_pending`, `input.fingerprint`, `input.revision`,
  `build.dss_feature`, `input.refused`).
- **Component commands are refused.** The `prototype` subcommands other than `inspect` (21 in all, listed
  in `COMPONENT_COMMANDS` in `lib.rs`) emit one component of a bundle without a qualification. A release
  build refuses them with `profile.unqualified`. Building with the Cargo feature `component-commands`
  re-enables them for development; nothing built that way is a release binary.
- **`capabilities` is a dry build.** It runs the full build into a temporary directory and discards
  the result, so it costs as much as a build.
- **No Python API yet.** The wheel ships the CLI binaries only. RAS Commander's `RasPrecompute`
  drives the comparison workflow.

## Build and dependencies

- **Style lints allowed.** The compiler crate allows 13 Clippy style lints at crate level
  (`chunks_exact_to_as_chunks`, `collapsible_if`, `comparison_to_empty`,
  `double_ended_iterator_last`, `filter_map_bool_then`, `large_enum_variant`, `manual_range_patterns`,
  `match_ref_pats`, `needless_borrow`, `needless_question_mark`, `too_many_arguments`,
  `type_complexity`, `useless_concat`). This keeps the qualified source unchanged. Each allowance
  should be removed as the code is cleaned up.
- **`hdf5-reader` version.** Pinned at `=0.12.1`, the siblings' release. The replay evidence for the bump
  from `=0.10.1` has no retained receipt hash here and is **unmeasured**.
- **In-house HDF writer.** `fast-precompute-hdf-writer` is this repository's own encoder. It is not
  yet shared with the sibling engines.
- **DSS reader.** Uses the crates.io `ras-commander-fast-dss-core =0.2.0`. The switch was replayed
  bitwise (see [validation.md](validation.md#checks-made-in-this-repository)).
- **No fixture-backed test in CI.** CI uses no model data. The 92-plan replay and native-oracle
  comparisons run as manual or scheduled jobs on a workstation or compute cluster.

## Evidence is not yet public

The comparison receipts cited in [validation.md](validation.md) are held by the maintainers, and
some contain local paths. **(accepted limitation, 0.1.0)** The release publishes the SHA-256 of
each retained receipt in the [evidence index](equivalence.md#evidence-index), not the receipts themselves. A scrubbed
evidence index with per-plan comparison summaries, dataset counts and sidecar hashes is not yet
published.

## Native defects

No HEC-RAS defect is reproduced or corrected by this engine at present, so there is no
`native-defects.md`. Two native behaviours affected native capture only:

- A retired bridge-conversion dialog appeared for JunctionHydraulics p03 and 3ReachUnsteady p02.
- A legacy `Run Sediment=0` text flag is read as disabled. That correction lives in RAS Commander.

## One-core frozen-geometry admission

`fast-precompute capabilities <PLAN> --cores 1 --frozen-geometry-ledger <FILE>`
checks the selected `.g##.hdf` against the reviewed fast-preprocess reference ledger. The ledger
lists native HEC-RAS geometry caches by SHA-256, the files that fast-preprocess was verified against.
It does not list fast-preprocess output, and this route refuses a geometry HDF written by
fast-preprocess because its SHA-256 differs from the native file's (measured; see
[equivalence.md](equivalence.md#geometry-written-by-fast-preprocess-020)).
The engine hashes the ledger before parsing it and looks up the geometry using the
SHA-256 of the compiled file. Only the fast-preprocess 0.2.0 ledger is accepted
(`QUALIFIED_LEDGER_SHA256S`; SHA-256 in the [evidence index](equivalence.md#evidence-index)), and only a
row from a recognized source host (`win702-a` or `win702-b`) with a non-empty `fp_commit` admits a geometry. The ledger key identifies the reference for diagnostics.
The selected plan's name and number do not select a ledger row.

The feature inventory reads the selected plan, unsteady flow and geometry cards.
It identifies feature families such as inline and lateral structures, gates, storage
areas, hydraulic connections, pumps, rules, breaching and DSS inputs. An unknown
geometry node gets its own refusal diagnostic. Recognized features also refuse
until a compiler for the complete combination passes retained native comparisons.
Feature compilers must validate the records, settings and geometry they consume.

A geometry pin alone cannot qualify a model. The inline-gate loss compiler
accepts one reach with cross sections, one inline structure with an in-file
time-series gate, and the qualified loss and solver settings. Use both flags
on the one-core route:

```text
fast-precompute capabilities <PLAN> --cores 1 --frozen-geometry-ledger <FILE> --geometry-refresh <HDF>
```

The refresh is a carrier dependency. The engine verifies it against the
frozen geometry and permits value changes in `/Geometry` `Geometry Time` and
the cross-section `Last Edited` compound member. The supplied refresh
provides the output timestamps. The route requires a refresh and refuses
other geometry changes. The existing BaldEagle, Chippewa, Weise, Muncie and
Davis routes retain their previous checks when the ledger option is omitted.
Pre-compute bitwise on fp-written tables inside a native carrier remains a
separate qualification result. The cold-run gate remains unmet.

### Modified Puls routing

The single-reach Modified Puls and rating compiler validates the solver
settings, in-file flow and rating series, and authored routing region and
curves. Use `--cores 1 --frozen-geometry-ledger <FILE>` with the frozen
compiled geometry installed as the selected `.g##.hdf`. This route uses
the pin directly. The authored routing curves supply the active Modified
Puls execution records.

The frozen geometry is a **CARRIER** dependency. The Modified Puls records
are **DERIVED** from the authored geometry. This evidence leaves the
cold-run gate unmet.

### Host-dependent core counts

Native HEC-RAS 7.0.2 writes the resolved core counts into
`/Plan Data/Plan Parameters` (`1D Cores`, `2D Cores (per mesh)`, `PS Cores`).
A plan card of 0 resolves to the host's active processor count. An explicit
card above the host count is clamped to the host count. Process affinity does
not change the result. Every profile was qualified on 8-processor hosts. The
engine rebases those values once, as `min(value, host)`, before it hands the
plan schema to the HDF writer. On an 8-processor host the schema is not
changed.

The count comes from `--host-processors N`, then
`FAST_PRECOMPUTE_HOST_PROCESSORS`, then Windows detection. Build and
capabilities reports record the count and its source.

Observed coverage (Ras.exe 7.0.2 SHA-256 `1681d635…`, strict pre-solve
captures, 2026-12-08):

| Host | Topology | Result |
| --- | --- | --- |
| Host 1 | 8 logical / 8 physical, one group | automatic 8; 8 with the HEC processes pinned to four CPUs |
| Host 2 | 4 logical / 4 physical, one group | automatic 4; Muncie p04 explicit 2D 6 clamped to 4 |
| Host 3 (retained natives) | 8 / 8 | BaldEagle explicit 2D 10 and 12 clamped to 8 |

The rule is not observed on hosts with simultaneous multithreading, more
than one processor group, or more than 8 processors, and not on non-Windows
hosts. Detection refuses those hosts (refusal key `host.processors`) unless
`--host-processors` is given. Most desktop hosts fall in this group, so this
is a release-readiness gap that 0.1.0 accepts as a limitation: such a host must pass `--host-processors`. Closing it needs the native API behind the
automatic count and its caps, plus native captures on an SMT host and on a
host with more than 8 logical processors.

End-to-end replay covers the 1D rebase only (ModPuls p03/p06, `1D Cores`
8 to 4). No pinned route admits a stock-cores 2D plan without `--cores 1`.
The 2D and pump-station rebase rests on unit tests and the Host 2 natives
(BaldEagle p19 `[4]`, Muncie p03 `[4]`, Muncie p04 `[4]`). No end-to-end build
covers it.

## Provenance-normalised cache admission (G1b)

Nine rows admit a second geometry cache form: BaldEagleCrkMulti2D p05, p13, p15, p17 and p18,
ContExp p03 (g02) and p04 (g03), Baxter p02 (g02), and UnsteadyEncroachment p02 (g01). Each row
keeps its exact pin. It also admits a cache whose fingerprint equals the row's pinned value after
a closed list of HEC-RAS provenance stamps is masked (`provenance_pin::G1B_PROVENANCE`):

- the `Last Edited` compound field of `/Geometry/Cross Sections/Attributes` and
  `/Geometry/Structures/Attributes`;
- `/Geometry` `Geometry Time` and `Terrain File Date` (root group only);
- `Data Date`, `Property Tables Last Computed`, `Land Cover Date Last Modified`,
  `Land Cover File Date` and `Terrain File Date` on each `/Geometry/2D Flow Areas/<area>` group;
- `Edited Date/Time` on each `/Geometry/Structures/Property Tables/<structure>` group.

A listed value is masked only when it parses as a HEC-RAS stamp. Masking keeps presence, datatype
and shape. Every other group, dataset, field and attribute compares exactly, and an object present
in only one cache is refused. No other row gets the normalisation.

This is equivalence of the cache **input** with HEC-RAS provenance stamps excluded. It is **not** a
claim that the cache bytes are equal. It credits no row: each row still needs a two-binary bitwise
replay against its batch-2 natives.

**Baxter p02 is admitted, not credited.** Its batch-2 cache also differs in the `/Geometry` root
`Terrain File Date` (a terrain file mtime, the same stamp class as the per-area attribute). The root
attribute was added to the list on 2026-12-08. All nine batch-2 caches now
reach their pins. Baxter, like the other eight rows, still needs its replay before it is credited.

## Open after 0.1.0

- **Amite WA3 crest end rule and roughness slot count (assumptions).** The WA3 crest end rule
  (observed on three connections) and the roughness slot count (71) are assumptions, each a single-capture constant until they are derived from native behaviour. A new inline
  structure or input needs its own capture until then.
- **Bald Eagle p06 precipitation weight rule.** It has no recorded origin. It is confirmed by a bitwise
  HEC-RAS comparison on Windows; on Linux it differs at rounding level in two weight datasets (see
  [BaldEagleCrkMulti2D](#baldeaglecrkmulti2d)).
- **Receipt hashes.** Rows that read `unmeasured` in [equivalence.md](equivalence.md) need a retained
  comparison receipt, cited in [validation.md](validation.md), before they are given a tier.
- **fast-preprocess chain.** Seven rows are measured. The remaining stock plans, the 11 one-core Bald
  Eagle rows, and the cases fast-preprocess refused (BaldEagleDamBrk p05, Chippewa_2D p02, Muncie) are
  not. fast-preprocess's 2D geometry omits datasets and attributes that the Bald Eagle g09 and Weise
  profiles pin, and the stamps of Bald Eagle p02, p04 and p19 are not masked by their profiles. Widening
  admission needs a decision on each, and a new receipt.
- **Wider stamp masks for these profiles (0.1.1).** Each mask comes with a native comparison for every
  row it would admit. No mask is added in 0.1.0. The refused cases are listed by plan in
  [equivalence.md](equivalence.md#geometry-written-by-fast-preprocess-020).
- **One-core captures** for the 81 stock plans and the Toro Negro Lower p08 reference that rest on
  8-core references.
- **Hosts the core-count rule does not cover:** simultaneous multithreading, more than one processor
  group, more than 8 logical processors, and non-Windows hosts.
- **Windows replay of the one-core rows.** The five frozen-geometry rows and the 11 BaldEagleCrkMulti2D
  one-core rows ran on the Linux binary against staged captures. They are claimed after the Windows
  replay; admission identity is shown row by row in [equivalence.md](equivalence.md).
- **Scrubbed evidence index** for the public repository.
