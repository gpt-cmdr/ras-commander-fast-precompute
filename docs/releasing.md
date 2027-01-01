# Releasing

The binary that is tested is the binary that ships: the publish step never rebuilds. A release is made in
three steps, and the workflows enforce the order.

The executables are reproducible from the same source: the Windows build passes `/Brepro` to the linker
and remaps the cargo registry path (`scripts/windows-repro-flags.py`), so two builds of source that
differs only in documentation give byte-identical `fast-precompute.exe` and
`fast-precompute-hdf-writer.exe`; the Linux executables are likewise identical. The archives and wheels
still differ when the documentation or README they pack differs, so a rebuilt asset is a different file
and needs its own checks: run the replay on the draft's downloaded assets, not on an earlier build.

**Windows: signed.** The release workflow signs both Windows programs as CLB Engineering Corporation, in the
zip and in the wheel, before the smoke test and `SHA256SUMS`. It signs only when it runs from a `v*` tag or
from `main`; a manual run from another branch builds an unsigned draft. A signature holds the time it was made, so a
signed program never has the SHA-256 of a rebuild, and the copies in the zip and the wheel differ from each
other. To compare the code, compare the Authenticode hashes, which leave the signature out:
`(Get-AppLockerFileInformation fast-precompute.exe).Hash` in Windows PowerShell gives the same value for the
signed and the unsigned file.

## 1. Build a draft

Push a `v*` tag whose version matches `Cargo.toml` and `pyproject.toml`, or run the **Release (build
a draft)** workflow with an existing tag. It builds, per platform, a
command-line archive (`fast-precompute` and `fast-precompute-hdf-writer`, `.zip` on Windows,
`.tar.gz` on Linux) and a binary wheel. The archive is built by `scripts/package-cli.sh`, the same
script the wheel-smoke workflow runs on every pull request. It then writes `SHA256SUMS` and creates a
**draft** GitHub release (not a prerelease) that holds exactly those files plus `SHA256SUMS`. The
workflow stops there and publishes nothing. The job log and the draft body print the SHA-256 of
`SHA256SUMS`.

**Linux: glibc 2.28 or newer (archive and wheel).** The Linux archive is built with `cargo zigbuild
--target x86_64-unknown-linux-gnu.2.28`, the same pinned `ziglang` (0.15.2) as the wheel
(`manylinux_2_28`), and `cargo-zigbuild` is pinned by exact version in `scripts/package-cli.sh`. A native
build on the runner would need the runner's glibc (2.35), which the loader refuses on older systems. The
release and wheel-smoke workflows then run `scripts/check-glibc-floor.py` on every Linux binary in the
archive and in the wheel. It fails when a non-weak symbol, or a version requirement the loader enforces,
is above the floor (default 2.28), and prints the highest non-weak and weak versions it found. Weak
references (such as `pidfd_getpid` at GLIBC_2.39) do not stop a program on an older glibc and are only
reported. `scripts/test_check_glibc_floor.py` exercises the check on crafted ELF images with known symbol
versions, and runs with the other script self-checks on every pull request.

## 2. Test the draft's binaries

Download the draft's assets and check them with `python scripts/release_tool.py verify DIR
--sums-sha256 HEX`. Run the equivalence rows in [equivalence.md](equivalence.md) and the replay in
[validation.md](validation.md) against **those downloaded binaries**, on a CLB workstation or compute
cluster that has the native HEC-RAS references. CI runners do not mount the fixtures. Record the
counts in the release pull request. A rebuilt binary, even from the same tag, is a different binary
and needs its own run.

## Draft replay rows

Step 2 runs these rows against the draft's downloaded binaries. They are listed in
[harness/replay_rows.json](../harness/replay_rows.json); this table is checked against that file by
`harness/test_replay_rows.py`. Each row names an abstract **native-reference location id**. The folder
behind an id exists only on the host that keeps the native HEC-RAS references; it is supplied at run time
and never recorded in this repository.

```text
python harness/replay_rows.py --assets DRAFT_ASSETS_DIR --sums-sha256 HEX \
    --locations LOCATIONS.json --ledger FROZEN_GEOMETRY_LEDGER.json --out NEW_DIR [--only REGEX] [--jobs N]
```

`--assets` is the folder of downloaded draft assets. The driver checks `SHA256SUMS` (as
`scripts/release_tool.py verify` does) and unpacks the command-line archive for the running platform;
`--binary` and `--writer` give the two executables directly instead. `LOCATIONS.json` is one JSON object
that maps location ids to folders. A native location holds the native pre-solve handoff
(`.pNN.tmp.hdf`, `.bNN`, `.xGG` and any external input the bundle names). An input location holds the
project as authored for the build, with no native output. The driver never writes to a location: it stages
a copy of the input (modification times kept) beside `--out`, runs `fast-precompute build`, and compares
the bundle with the native folder using [harness/compare_bundle.py](../harness/compare_bundle.py). The
native outputs are checked against the SHA-256 values in the row before anything runs.

Row statuses are `equivalent`, `different`, `refused`, `error`, `native-mismatch` (a native output does not
hash to the row), `input-mismatch` (a staged input does not hash to the file the row records) and
`unlocated` (no folder for an id). `unlocated` is not a pass: the row is unmeasured on that run. Each row
states what it expects: `equivalent` (the default), `equivalent-under-allowlist` or `refused` with the
refusal key the build reports. A row counts as expected when its status matches; exit code 0 needs every
selected row to be as expected, so a documented refusal does not fail a run, and an `equivalent` row that
turns out `different` does. Chippewa_2D p02 and DavisStormSystem p02 are `equivalent-under-allowlist` and
fp-chain BaldEagleDamBrk p18 is too: each carries its scoped exceptions in the row. The exceptions apply
only when the staged input hashes to the file the row records (Davis: eight attributes on one
`DavisStormSystem.g02.hdf`; fp-chain p18: eight per-area stamps, and only when the build report names
fast-preprocess as the geometry source). A ninth differing attribute is a difference. An argument of the
form `{native}` in a row's `build_args` expands to the row's native-reference folder at run time, so the
manifest holds no paths.

| Group | Rows | Count |
| --- | --- | --- |
| `stock-702/` | the 92 registered HEC-RAS 7.0.2 example plans, archived references (8 cores) | 92 |
| `one-core/baldeaglecrkmulti2d-*` | the 11 BaldEagleCrkMulti2D one-core plans | 11 |
| `one-core/contexp-*`, `one-core/modpulsroutingtes-*` | the frozen-geometry inline-gate and Modified Puls rows (ContExp p01/p03/p04, ModPulsRoutingTes p03/p06) | 5 |
| `ebfe/` | the Amite WA2 plan and the Amite WA3 one-core L1 row | 2 |
| `fp-chain/` | plans built from a geometry HDF that fast-preprocess v0.2.0 wrote (ContExp p01/p03/p04, ModPulsRoutingTes p03/p06, HagerLatWeir p07, BaldEagleDamBrk p18) | 7 |

<!-- replay-rows-begin -->
| Row | Kind | Plan | Native-reference location | Input location |
| --- | --- | --- | --- | --- |
| `stock-702/sedrulelat-p05` | stock | SedRuleLat.p05 | `stock-702/sedrulelat-p05` | `stock-702-inputs/sedrulelat-p05` |
| `stock-702/baxter-p02` | stock | Baxter.p02 | `stock-702/baxter-p02` | `stock-702-inputs/baxter-p02` |
| `stock-702/baldeagle-p01` | stock | BaldEagle.p01 | `stock-702/baldeagle-p01` | `stock-702-inputs/baldeagle-p01` |
| `stock-702/beaver-p03` | stock | beaver.p03 | `stock-702/beaver-p03` | `stock-702-inputs/beaver-p03` |
| `stock-702/contexp-p01` | stock | ContExp.p01 | `stock-702/contexp-p01` | `stock-702-inputs/contexp-p01` |
| `stock-702/contexp-p03` | stock | ContExp.p03 | `stock-702/contexp-p03` | `stock-702-inputs/contexp-p03` |
| `stock-702/contexp-p04` | stock | ContExp.p04 | `stock-702/contexp-p04` | `stock-702-inputs/contexp-p04` |
| `stock-702/beav-culvert-p01` | stock | Beav_Culvert.p01 | `stock-702/beav-culvert-p01` | `stock-702-inputs/beav-culvert-p01` |
| `stock-702/culvertflap-p01` | stock | CulvertFlap.p01 | `stock-702/culvertflap-p01` | `stock-702-inputs/culvertflap-p01` |
| `stock-702/baldeagledambrk-p02-dam-breaching` | stock | BaldEagleDamBrk.p02 | `stock-702/baldeagledambrk-p02-dam-breaching` | `stock-702-inputs/baldeagledambrk-p02-dam-breaching` |
| `stock-702/baldeagledambrk-p03-dam-breaching` | stock | BaldEagleDamBrk.p03 | `stock-702/baldeagledambrk-p03-dam-breaching` | `stock-702-inputs/baldeagledambrk-p03-dam-breaching` |
| `stock-702/baldeagledambrk-p04-dam-breaching` | stock | BaldEagleDamBrk.p04 | `stock-702/baldeagledambrk-p04-dam-breaching` | `stock-702-inputs/baldeagledambrk-p04-dam-breaching` |
| `stock-702/baldeagledambrk-p05-dam-breaching` | stock | BaldEagleDamBrk.p05 | `stock-702/baldeagledambrk-p05-dam-breaching` | `stock-702-inputs/baldeagledambrk-p05-dam-breaching` |
| `stock-702/baldeagledambrk-p06-dam-breaching` | stock | BaldEagleDamBrk.p06 | `stock-702/baldeagledambrk-p06-dam-breaching` | `stock-702-inputs/baldeagledambrk-p06-dam-breaching` |
| `stock-702/baldeagledambrk-p07` | stock | BaldEagleDamBrk.p07 | `stock-702/baldeagledambrk-p07` | `stock-702-inputs/baldeagledambrk-p07` |
| `stock-702/baldeagledambrk-p08` | stock | BaldEagleDamBrk.p08 | `stock-702/baldeagledambrk-p08` | `stock-702-inputs/baldeagledambrk-p08` |
| `stock-702/baldeagledambrk-p09` | stock | BaldEagleDamBrk.p09 | `stock-702/baldeagledambrk-p09` | `stock-702-inputs/baldeagledambrk-p09` |
| `stock-702/baldeagledambrk-p10` | stock | BaldEagleDamBrk.p10 | `stock-702/baldeagledambrk-p10` | `stock-702-inputs/baldeagledambrk-p10` |
| `stock-702/baldeagledambrk-p11` | stock | BaldEagleDamBrk.p11 | `stock-702/baldeagledambrk-p11` | `stock-702-inputs/baldeagledambrk-p11` |
| `stock-702/elevcontroledgates-p01` | stock | ElevControledGates.p01 | `stock-702/elevcontroledgates-p01` | `stock-702-inputs/elevcontroledgates-p01` |
| `stock-702/inline-3gates-p01` | stock | Inline_3Gates.p01 | `stock-702/inline-3gates-p01` | `stock-702-inputs/inline-3gates-p01` |
| `stock-702/ibstageflowtest-p01` | stock | IBStageFlowTest.p01 | `stock-702/ibstageflowtest-p01` | `stock-702-inputs/ibstageflowtest-p01` |
| `stock-702/junctionhydraulics-p01` | stock | JunctionHydraulics.p01 | `stock-702/junctionhydraulics-p01` | `stock-702-inputs/junctionhydraulics-p01` |
| `stock-702/junctionhydraulics-p02` | stock | JunctionHydraulics.p02 | `stock-702/junctionhydraulics-p02` | `stock-702-inputs/junctionhydraulics-p02` |
| `stock-702/junctionhydraulics-p03` | stock | JunctionHydraulics.p03 | `stock-702/junctionhydraulics-p03` | `stock-702-inputs/junctionhydraulics-p03` |
| `stock-702/junctionhydraulics-p04` | stock | JunctionHydraulics.p04 | `stock-702/junctionhydraulics-p04` | `stock-702-inputs/junctionhydraulics-p04` |
| `stock-702/twogategrps-p01` | stock | TwoGateGrps.p01 | `stock-702/twogategrps-p01` | `stock-702-inputs/twogategrps-p01` |
| `stock-702/latmultxs-p01` | stock | LatMultXS.p01 | `stock-702/latmultxs-p01` | `stock-702-inputs/latmultxs-p01` |
| `stock-702/3reach-with-lat-p01` | stock | 3Reach_with_Lat.p01 | `stock-702/3reach-with-lat-p01` | `stock-702-inputs/3reach-with-lat-p01` |
| `stock-702/beav-lateral-p01` | stock | Beav_Lateral.p01 | `stock-702/beav-lateral-p01` | `stock-702-inputs/beav-lateral-p01` |
| `stock-702/latweirculverts-p01` | stock | LatWeirCulverts.p01 | `stock-702/latweirculverts-p01` | `stock-702-inputs/latweirculverts-p01` |
| `stock-702/leveebreach-p01` | stock | LeveeBreach.p01 | `stock-702/leveebreach-p01` | `stock-702-inputs/leveebreach-p01` |
| `stock-702/mixedflow-p02` | stock | MixedFlow.p02 | `stock-702/mixedflow-p02` | `stock-702-inputs/mixedflow-p02` |
| `stock-702/3reachunsteady-p01` | stock | 3ReachUnsteady.p01 | `stock-702/3reachunsteady-p01` | `stock-702-inputs/3reachunsteady-p01` |
| `stock-702/3reachunsteady-p02` | stock | 3ReachUnsteady.p02 | `stock-702/3reachunsteady-p02` | `stock-702-inputs/3reachunsteady-p02` |
| `stock-702/rock-test-p02` | stock | ROCK_TEST.p02 | `stock-702/rock-test-p02` | `stock-702-inputs/rock-test-p02` |
| `stock-702/stpaul-p03` | stock | StPaul.p03 | `stock-702/stpaul-p03` | `stock-702-inputs/stpaul-p03` |
| `stock-702/pumprule-p03` | stock | PumpRule.p03 | `stock-702/pumprule-p03` | `stock-702-inputs/pumprule-p03` |
| `stock-702/pumps-p01-pumping-station-with-rules` | stock | Pumps.p01 | `stock-702/pumps-p01-pumping-station-with-rules` | `stock-702-inputs/pumps-p01-pumping-station-with-rules` |
| `stock-702/pumps-p01-pumping-station` | stock | Pumps.p01 | `stock-702/pumps-p01-pumping-station` | `stock-702-inputs/pumps-p01-pumping-station` |
| `stock-702/canal-p01` | stock | Canal.p01 | `stock-702/canal-p01` | `stock-702-inputs/canal-p01` |
| `stock-702/ruleandtimeseries-p01` | stock | RuleAndTimeSeries.p01 | `stock-702/ruleandtimeseries-p01` | `stock-702-inputs/ruleandtimeseries-p01` |
| `stock-702/rulepoolandlat-p01` | stock | RulePoolAndLat.p01 | `stock-702/rulepoolandlat-p01` | `stock-702-inputs/rulepoolandlat-p01` |
| `stock-702/ruletimeofday-p01` | stock | RuleTimeofDay.p01 | `stock-702/ruletimeofday-p01` | `stock-702-inputs/ruletimeofday-p01` |
| `stock-702/baldedmbrk-p01` | stock | BaldEDmbrk.p01 | `stock-702/baldedmbrk-p01` | `stock-702-inputs/baldedmbrk-p01` |
| `stock-702/l40-levee-outflow-h-p06` | stock | L40_Levee_Outflow_H.p06 | `stock-702/l40-levee-outflow-h-p06` | `stock-702-inputs/l40-levee-outflow-h-p06` |
| `stock-702/leveebreacherosion-p01` | stock | LeveeBreachErosion.p01 | `stock-702/leveebreacherosion-p01` | `stock-702-inputs/leveebreacherosion-p01` |
| `stock-702/beaver-ls-saconn-p01` | stock | Beaver_LS_SAConn.p01 | `stock-702/beaver-ls-saconn-p01` | `stock-702-inputs/beaver-ls-saconn-p01` |
| `stock-702/ungaged-area-p02` | stock | Ungaged_area.p02 | `stock-702/ungaged-area-p02` | `stock-702-inputs/ungaged-area-p02` |
| `stock-702/ungaged-area-p03` | stock | Ungaged_area.p03 | `stock-702/ungaged-area-p03` | `stock-702-inputs/ungaged-area-p03` |
| `stock-702/unsteadyencroachment-p02` | stock | UnsteadyEncroachment.p02 | `stock-702/unsteadyencroachment-p02` | `stock-702-inputs/unsteadyencroachment-p02` |
| `stock-702/unsteadyencroachment-p03` | stock | UnsteadyEncroachment.p03 | `stock-702/unsteadyencroachment-p03` | `stock-702-inputs/unsteadyencroachment-p03` |
| `stock-702/chippewa-2d-p02` | stock | Chippewa_2D.p02 | `stock-702/chippewa-2d-p02` | `stock-702-inputs/chippewa-2d-p02` |
| `stock-702/weise-p01` | stock | Weise.p01 | `stock-702/weise-p01` | `stock-702-inputs/weise-p01` |
| `stock-702/baldeagledambrk-p01` | stock | BaldEagleDamBrk.p01 | `stock-702/baldeagledambrk-p01` | `stock-702-inputs/baldeagledambrk-p01` |
| `stock-702/baldeagledambrk-p02-baldeaglecrkmulti2d` | stock | BaldEagleDamBrk.p02 | `stock-702/baldeagledambrk-p02-baldeaglecrkmulti2d` | `stock-702-inputs/baldeagledambrk-p02-baldeaglecrkmulti2d` |
| `stock-702/baldeagledambrk-p03-baldeaglecrkmulti2d` | stock | BaldEagleDamBrk.p03 | `stock-702/baldeagledambrk-p03-baldeaglecrkmulti2d` | `stock-702-inputs/baldeagledambrk-p03-baldeaglecrkmulti2d` |
| `stock-702/baldeagledambrk-p04-baldeaglecrkmulti2d` | stock | BaldEagleDamBrk.p04 | `stock-702/baldeagledambrk-p04-baldeaglecrkmulti2d` | `stock-702-inputs/baldeagledambrk-p04-baldeaglecrkmulti2d` |
| `stock-702/baldeagledambrk-p05-baldeaglecrkmulti2d` | stock | BaldEagleDamBrk.p05 | `stock-702/baldeagledambrk-p05-baldeaglecrkmulti2d` | `stock-702-inputs/baldeagledambrk-p05-baldeaglecrkmulti2d` |
| `stock-702/baldeagledambrk-p06-baldeaglecrkmulti2d` | stock | BaldEagleDamBrk.p06 | `stock-702/baldeagledambrk-p06-baldeaglecrkmulti2d` | `stock-702-inputs/baldeagledambrk-p06-baldeaglecrkmulti2d` |
| `stock-702/baldeagledambrk-p13` | stock | BaldEagleDamBrk.p13 | `stock-702/baldeagledambrk-p13` | `stock-702-inputs/baldeagledambrk-p13` |
| `stock-702/baldeagledambrk-p15` | stock | BaldEagleDamBrk.p15 | `stock-702/baldeagledambrk-p15` | `stock-702-inputs/baldeagledambrk-p15` |
| `stock-702/baldeagledambrk-p17` | stock | BaldEagleDamBrk.p17 | `stock-702/baldeagledambrk-p17` | `stock-702-inputs/baldeagledambrk-p17` |
| `stock-702/baldeagledambrk-p18` | stock | BaldEagleDamBrk.p18 | `stock-702/baldeagledambrk-p18` | `stock-702-inputs/baldeagledambrk-p18` |
| `stock-702/baldeagledambrk-p19` | stock | BaldEagleDamBrk.p19 | `stock-702/baldeagledambrk-p19` | `stock-702-inputs/baldeagledambrk-p19` |
| `stock-702/muncie-p01` | stock | Muncie.p01 | `stock-702/muncie-p01` | `stock-702-inputs/muncie-p01` |
| `stock-702/muncie-p03` | stock | Muncie.p03 | `stock-702/muncie-p03` | `stock-702-inputs/muncie-p03` |
| `stock-702/muncie-p04` | stock | Muncie.p04 | `stock-702/muncie-p04` | `stock-702-inputs/muncie-p04` |
| `stock-702/diamond-p01` | stock | Diamond.p01 | `stock-702/diamond-p01` | `stock-702-inputs/diamond-p01` |
| `stock-702/inlinestructuree-p01` | stock | InlineStructureE.p01 | `stock-702/inlinestructuree-p01` | `stock-702-inputs/inlinestructuree-p01` |
| `stock-702/modpulsroutingtes-p03` | stock | ModPulsRoutingTes.p03 | `stock-702/modpulsroutingtes-p03` | `stock-702-inputs/modpulsroutingtes-p03` |
| `stock-702/modpulsroutingtes-p06` | stock | ModPulsRoutingTes.p06 | `stock-702/modpulsroutingtes-p06` | `stock-702-inputs/modpulsroutingtes-p06` |
| `stock-702/hagerlatweir-p06` | stock | HagerLatWeir.p06 | `stock-702/hagerlatweir-p06` | `stock-702-inputs/hagerlatweir-p06` |
| `stock-702/hagerlatweir-p07` | stock | HagerLatWeir.p07 | `stock-702/hagerlatweir-p07` | `stock-702-inputs/hagerlatweir-p07` |
| `stock-702/hagerlatweir-p08` | stock | HagerLatWeir.p08 | `stock-702/hagerlatweir-p08` | `stock-702-inputs/hagerlatweir-p08` |
| `stock-702/overflow-p01` | stock | Overflow.p01 | `stock-702/overflow-p01` | `stock-702-inputs/overflow-p01` |
| `stock-702/overflow-p02` | stock | Overflow.p02 | `stock-702/overflow-p02` | `stock-702-inputs/overflow-p02` |
| `stock-702/overflow-p03` | stock | Overflow.p03 | `stock-702/overflow-p03` | `stock-702-inputs/overflow-p03` |
| `stock-702/overflow-p04` | stock | Overflow.p04 | `stock-702/overflow-p04` | `stock-702-inputs/overflow-p04` |
| `stock-702/overflow-p05` | stock | Overflow.p05 | `stock-702/overflow-p05` | `stock-702-inputs/overflow-p05` |
| `stock-702/overflow-p06` | stock | Overflow.p06 | `stock-702/overflow-p06` | `stock-702-inputs/overflow-p06` |
| `stock-702/overflow-p07` | stock | Overflow.p07 | `stock-702/overflow-p07` | `stock-702-inputs/overflow-p07` |
| `stock-702/beaversaleak-p01` | stock | BeaverSALeak.p01 | `stock-702/beaversaleak-p01` | `stock-702-inputs/beaversaleak-p01` |
| `stock-702/groundwaterinterac-p01` | stock | GroundwaterInterac.p01 | `stock-702/groundwaterinterac-p01` | `stock-702-inputs/groundwaterinterac-p01` |
| `stock-702/groundwaterinterac-p02` | stock | GroundwaterInterac.p02 | `stock-702/groundwaterinterac-p02` | `stock-702-inputs/groundwaterinterac-p02` |
| `stock-702/orleansex-p02` | stock | OrleansEx.p02 | `stock-702/orleansex-p02` | `stock-702-inputs/orleansex-p02` |
| `stock-702/manning-sncalibra-p01` | stock | Manning'snCalibra.p01 | `stock-702/manning-sncalibra-p01` | `stock-702-inputs/manning-sncalibra-p01` |
| `stock-702/manning-sncalibra-p02` | stock | Manning'snCalibra.p02 | `stock-702/manning-sncalibra-p02` | `stock-702-inputs/manning-sncalibra-p02` |
| `stock-702/manning-sncalibra-p03` | stock | Manning'snCalibra.p03 | `stock-702/manning-sncalibra-p03` | `stock-702-inputs/manning-sncalibra-p03` |
| `stock-702/manning-sncalibra-p04` | stock | Manning'snCalibra.p04 | `stock-702/manning-sncalibra-p04` | `stock-702-inputs/manning-sncalibra-p04` |
| `stock-702/manning-sncalibra-p05` | stock | Manning'snCalibra.p05 | `stock-702/manning-sncalibra-p05` | `stock-702-inputs/manning-sncalibra-p05` |
| `stock-702/davisstormsystem-p02` | stock | DavisStormSystem.p02 | `stock-702/davisstormsystem-p02` | `stock-702-inputs/davisstormsystem-p02` |
| `one-core/contexp-p01` | one-core-ledger | ContExp.p01 | `one-core/contexp-p01` | `one-core/contexp-p01-inputs` |
| `one-core/contexp-p03` | one-core-ledger | ContExp.p03 | `one-core/contexp-p03` | `one-core/contexp-p03-inputs` |
| `one-core/contexp-p04` | one-core-ledger | ContExp.p04 | `one-core/contexp-p04` | `one-core/contexp-p04-inputs` |
| `one-core/modpulsroutingtes-p03` | one-core-ledger | ModPulsRoutingTes.p03 | `one-core/modpulsroutingtes-p03` | `one-core/modpulsroutingtes-p03-inputs` |
| `one-core/modpulsroutingtes-p06` | one-core-ledger | ModPulsRoutingTes.p06 | `one-core/modpulsroutingtes-p06` | `one-core/modpulsroutingtes-p06-inputs` |
| `one-core/baldeaglecrkmulti2d-p01` | one-core-bald | BaldEagleDamBrk.p01 | `one-core/baldeaglecrkmulti2d-p01` | `one-core/baldeaglecrkmulti2d-p01-inputs` |
| `one-core/baldeaglecrkmulti2d-p02` | one-core-bald | BaldEagleDamBrk.p02 | `one-core/baldeaglecrkmulti2d-p02` | `one-core/baldeaglecrkmulti2d-p02-inputs` |
| `one-core/baldeaglecrkmulti2d-p03` | one-core-bald | BaldEagleDamBrk.p03 | `one-core/baldeaglecrkmulti2d-p03` | `one-core/baldeaglecrkmulti2d-p03-inputs` |
| `one-core/baldeaglecrkmulti2d-p04` | one-core-bald | BaldEagleDamBrk.p04 | `one-core/baldeaglecrkmulti2d-p04` | `one-core/baldeaglecrkmulti2d-p04-inputs` |
| `one-core/baldeaglecrkmulti2d-p05` | one-core-bald | BaldEagleDamBrk.p05 | `one-core/baldeaglecrkmulti2d-p05` | `one-core/baldeaglecrkmulti2d-p05-inputs` |
| `one-core/baldeaglecrkmulti2d-p06` | one-core-bald | BaldEagleDamBrk.p06 | `one-core/baldeaglecrkmulti2d-p06` | `one-core/baldeaglecrkmulti2d-p06-inputs` |
| `one-core/baldeaglecrkmulti2d-p13` | one-core-bald | BaldEagleDamBrk.p13 | `one-core/baldeaglecrkmulti2d-p13` | `one-core/baldeaglecrkmulti2d-p13-inputs` |
| `one-core/baldeaglecrkmulti2d-p15` | one-core-bald | BaldEagleDamBrk.p15 | `one-core/baldeaglecrkmulti2d-p15` | `one-core/baldeaglecrkmulti2d-p15-inputs` |
| `one-core/baldeaglecrkmulti2d-p17` | one-core-bald | BaldEagleDamBrk.p17 | `one-core/baldeaglecrkmulti2d-p17` | `one-core/baldeaglecrkmulti2d-p17-inputs` |
| `one-core/baldeaglecrkmulti2d-p18` | one-core-bald | BaldEagleDamBrk.p18 | `one-core/baldeaglecrkmulti2d-p18` | `one-core/baldeaglecrkmulti2d-p18-inputs` |
| `one-core/baldeaglecrkmulti2d-p19` | one-core-bald | BaldEagleDamBrk.p19 | `one-core/baldeaglecrkmulti2d-p19` | `one-core/baldeaglecrkmulti2d-p19-inputs` |
| `ebfe/amite-wa2-p01` | ebfe | WA2.p01 | `ebfe/amite-wa2-native` | `ebfe/amite-wa2-inputs` |
| `ebfe/amite-wa3-p01-l1` | ebfe-one-core | Amite_WA3.p01 | `ebfe/amite-wa3-native` | `ebfe/amite-wa3-inputs` |
| `fp-chain/contexp-p01` | fp-chain | ContExp.p01 | `stock-702/contexp-p01` | `fp-chain-inputs/contexp-p01` |
| `fp-chain/contexp-p03` | fp-chain | ContExp.p03 | `stock-702/contexp-p03` | `fp-chain-inputs/contexp-p03` |
| `fp-chain/contexp-p04` | fp-chain | ContExp.p04 | `stock-702/contexp-p04` | `fp-chain-inputs/contexp-p04` |
| `fp-chain/modpulsroutingtes-p03` | fp-chain | ModPulsRoutingTes.p03 | `stock-702/modpulsroutingtes-p03` | `fp-chain-inputs/modpulsroutingtes-p03` |
| `fp-chain/modpulsroutingtes-p06` | fp-chain | ModPulsRoutingTes.p06 | `stock-702/modpulsroutingtes-p06` | `fp-chain-inputs/modpulsroutingtes-p06` |
| `fp-chain/hagerlatweir-p07` | fp-chain | HagerLatWeir.p07 | `stock-702/hagerlatweir-p07` | `fp-chain-inputs/hagerlatweir-p07` |
| `fp-chain/baldeagledambrk-p18` | fp-chain | BaldEagleDamBrk.p18 | `stock-702/baldeagledambrk-p18` | `fp-chain-inputs/baldeagledambrk-p18` |
<!-- replay-rows-end -->

## 3. Verify and publish

A maintainer runs **Release (verify and publish)** by hand with the tag and the SHA-256 of
`SHA256SUMS` recorded in step 2. The job downloads the draft's assets and requires that

- `SHA256SUMS` hashes to the value entered;
- every file listed in `SHA256SUMS` matches its line;
- the draft holds no other asset.

Only then does it change the draft to published. It never builds. Any difference fails the job and
leaves the draft as it was.

## Guards

Every job runs on CLB runners only. `permissions` is `contents: read` except for the one job in each
release workflow that writes the release. Neither workflow runs on a pull request, and neither
publishes to crates.io or PyPI; nothing is published to a registry until a maintainer decides to.

`scripts/test_release_tool.py` exercises the checksum, draft and publish logic against an in-memory
fake of the release API, so the verification path is tested without a tag.
