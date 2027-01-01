# Equivalence

One row per model and plan that this engine supports or explicitly refuses. A row records what was
compared, at which HEC-RAS version and core count, which tier the comparison reached, what the engine
refuses for that model, and the SHA-256 of the retained comparison receipt. A row applies only to the
exact project, plan, input revisions and geometry cache it names. It does not extend to other inputs.
The engine is an independent open source project. These comparisons are RAS Commander evidence and
imply no endorsement by HEC, USACE, FEMA or USGS.

Bundles built with `--general-2d` or `--general-1d` have no rows here, because these routes admit features rather than
named plans. Their comparisons are in validation.md, for the [2D route](validation.md#general-2d-route) and the
[1D route](validation.md#general-1d-route).

## How to read the table

| Column | Meaning |
| --- | --- |
| Model / plan | Project and plan number. The source of each model is named in its section |
| HEC-RAS | Version of the native pre-solve handoff used as the reference |
| Ref. cores | Core count recorded for the reference capture (`1D Cores`). `unrecorded` when no retained record states it |
| Tier | `bitwise`, `equivalent-under-allowlist`, `refused` or `unmeasured` (below) |
| Refused (key) | The refusal keys `capabilities` reports for that model. `input.fingerprint` and `input.revision` mean any input that differs from the fingerprinted revision; `profile.unqualified` means no qualified profile |
| Evidence SHA-256 | SHA-256 of the retained comparison receipt. `unmeasured` when none is retained |

Tiers:

- **bitwise** - every compared HDF dataset, included attribute, encoding and storage layout matched a strict
  native pre-solve handoff, and both sidecars (`.bNN`, `.xGG`) were byte-identical, with only the three
  default metadata exceptions in [validation.md](validation.md#equivalence-criteria).
- **equivalent-under-allowlist** ("equivalent except listed attributes") - the same comparison passed with a
  scoped exception beyond those three, named for that case and listed in its row, or an external HDF input
  matched by content rather than bytes (`container_only`). It is a separate tier from `bitwise`.
- **refused** - the engine refuses the plan before publishing anything. The key says why.
- **unmeasured** - no retained receipt backs a tier, so none is stated. A row is never given a tier by inference.

How rules were found and which are assumptions: [validation.md](validation.md#how-rules-were-established).

The receipts are held by the maintainers and are cited here by SHA-256 only (see the
[evidence index](#evidence-index)). A cell that reads `unmeasured` does not mean the comparison failed; it
means this page holds no receipt hash for it. Refusals are properties of the engine's profile table, and
their rows read `unmeasured` because no comparison receipt backs a refusal.

The fast-preprocess to fast-precompute chain (a geometry cache written by fast-preprocess, then a plan
built from it) is measured only for the rows in
[Geometry written by fast-preprocess 0.2.0](#geometry-written-by-fast-preprocess-020). Every row in the
other sections was built from a geometry cache written by HEC-RAS, as the table states.

## HEC example projects (HEC-RAS 7.0.2)

Source: the official HEC-RAS 7.0.2 example archive, [HEC release 1.0.48](https://github.com/HydrologicEngineeringCenter/hec-downloads/releases/tag/1.0.48).
The 92 registered unsteady plans are listed. Archived references record 8 cores
(core-count audit receipt in the [evidence index](#evidence-index)). The 11 BaldEagleCrkMulti2D plans also
have one-core captures; both counts are shown. Per-plan dataset counts are in
[stock-702-plans.md](stock-702-plans.md). The tier and evidence of each row come from the stock
qualification ledger, which records each plan's comparison, except BaldEagleCrkMulti2D p03 and p06.
**90 of the 92 plans pass.** The two that are not equivalent are p03 and p06 on the 8-core archived
reference: the engine refuses both with `input.fingerprint` because the stock g09 geometry cache in the
example archive is not the qualified one, so they carry no 8-core comparison. Their one-core results are
listed in their rows. Chippewa_2D p02
and DavisStormSystem p02 passed with scoped timestamp exceptions and are recorded as
`equivalent-under-allowlist` ([validation.md](validation.md#equivalence-criteria)).

| Model / plan | HEC-RAS | Ref. cores | Tier | Refused (key) | Evidence SHA-256 |
| --- | --- | --- | --- | --- | --- |
| SedRuleLat p05 <!-- route: SedRuleLat.prj 05 --><!-- profile: sedrulelat-7.0.2-1d-sediment --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Baxter p02 <!-- route: Baxter.prj 02 --><!-- profile: baxter-7.0.2-1d-p02 --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagle p01 <!-- route: BaldEagle.prj 01 --><!-- profile: bald-eagle-legacy-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| beaver p03 <!-- route: beaver.prj 03 --><!-- profile: beaver-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| ContExp p01 <!-- route: ContExp.prj 01 --><!-- profile: contexp-minor-loss-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| ContExp p03 <!-- route: ContExp.prj 03 --><!-- profile: contexp-minor-loss-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| ContExp p04 <!-- route: ContExp.prj 04 --><!-- profile: contexp-minor-loss-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Beav_Culvert p01 <!-- route: Beav_Culvert.prj 01 --><!-- profile: beaver-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| CulvertFlap p01 <!-- route: CulvertFlap.prj 01 --><!-- profile: beaver-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleDamBrk (1D) p02 <!-- route: BaldEagleDamBrk.prj 02 1d --><!-- profile: bald-eagle-7.0.2-1d-dam-breach --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleDamBrk (1D) p03 <!-- route: BaldEagleDamBrk.prj 03 1d --><!-- profile: bald-eagle-7.0.2-1d-dam-breach --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleDamBrk (1D) p04 <!-- route: BaldEagleDamBrk.prj 04 1d --><!-- profile: bald-eagle-7.0.2-1d-dam-breach --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleDamBrk (1D) p05 <!-- route: BaldEagleDamBrk.prj 05 1d --><!-- profile: bald-eagle-7.0.2-1d-dam-breach --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleDamBrk (1D) p06 <!-- route: BaldEagleDamBrk.prj 06 1d --><!-- profile: bald-eagle-7.0.2-1d-dam-breach --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleDamBrk (1D) p07 <!-- route: BaldEagleDamBrk.prj 07 1d --><!-- profile: bald-eagle-7.0.2-1d-dam-breach --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleDamBrk (1D) p08 <!-- route: BaldEagleDamBrk.prj 08 1d --><!-- profile: bald-eagle-7.0.2-1d-dam-breach --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleDamBrk (1D) p09 <!-- route: BaldEagleDamBrk.prj 09 1d --><!-- profile: bald-eagle-7.0.2-1d-dam-breach --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleDamBrk (1D) p10 <!-- route: BaldEagleDamBrk.prj 10 1d --><!-- profile: bald-eagle-7.0.2-1d-dam-breach --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleDamBrk (1D) p11 <!-- route: BaldEagleDamBrk.prj 11 1d --><!-- profile: bald-eagle-7.0.2-1d-dam-breach --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| ElevControledGates p01 <!-- route: ElevControledGates.prj 01 --><!-- profile: stock-connected-gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Inline_3Gates p01 <!-- route: Inline_3Gates.prj 01 --><!-- profile: inline-3gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| IBStageFlowTest p01 <!-- route: IBStageFlowTest.prj 01 --><!-- profile: internal-stage-flow-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| JunctionHydraulics p01 <!-- route: JunctionHydraulics.prj 01 --><!-- profile: stock-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| JunctionHydraulics p02 <!-- route: JunctionHydraulics.prj 02 --><!-- profile: stock-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| JunctionHydraulics p03 <!-- route: JunctionHydraulics.prj 03 --><!-- profile: junction-hydraulics-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| JunctionHydraulics p04 <!-- route: JunctionHydraulics.prj 04 --><!-- profile: junction-hydraulics-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| TwoGateGrps p01 <!-- route: TwoGateGrps.prj 01 --><!-- profile: two-gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| LatMultXS p01 <!-- route: LatMultXS.prj 01 --><!-- profile: beaver-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| 3Reach_with_Lat p01 <!-- route: 3Reach_with_Lat.prj 01 --><!-- profile: three-reaches-lateral-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Beav_Lateral p01 <!-- route: Beav_Lateral.prj 01 --><!-- profile: beaver-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| LatWeirCulverts p01 <!-- route: LatWeirCulverts.prj 01 --><!-- profile: beaver-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| LeveeBreach p01 <!-- route: LeveeBreach.prj 01 --><!-- profile: stock-lateral-levee-breach-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| MixedFlow p02 <!-- route: MixedFlow.prj 02 --><!-- profile: mixed-flow-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| 3ReachUnsteady p01 <!-- route: 3ReachUnsteady.prj 01 --><!-- profile: stock-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| 3ReachUnsteady p02 <!-- route: 3ReachUnsteady.prj 02 --><!-- profile: three-reach-unsteady-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| ROCK_TEST p02 <!-- route: ROCK_TEST.prj 02 --><!-- profile: stock-navigation-dams-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| StPaul p03 <!-- route: StPaul.prj 03 --><!-- profile: stock-navigation-dams-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| PumpRule p03 <!-- route: PumpRule.prj 03 --><!-- profile: stock-pump-stations-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Pumps p01 (Pumping Station with Rules) <!-- route: Pumps.prj 01 --><!-- profile: stock-pump-stations-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Pumps p01 (Pumping Station) <!-- route: Pumps.prj 01 --><!-- profile: stock-pump-stations-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Canal p01 <!-- route: Canal.prj 01 --><!-- profile: stock-rule-operations-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| RuleAndTimeSeries p01 <!-- route: RuleAndTimeSeries.prj 01 --><!-- profile: stock-rule-operations-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| RulePoolAndLat p01 <!-- route: RulePoolAndLat.prj 01 --><!-- profile: stock-rule-operations-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| RuleTimeofDay p01 <!-- route: RuleTimeofDay.prj 01 --><!-- profile: stock-rule-operations-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEDmbrk p01 <!-- route: BaldEDmbrk.prj 01 --><!-- profile: bald-eagle-legacy-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| L40_Levee_Outflow_H p06 <!-- route: L40_Levee_Outflow_H.prj 06 --><!-- profile: stock-l40-levee-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| LeveeBreachErosion p01 <!-- route: LeveeBreachErosion.prj 01 --><!-- profile: stock-lateral-levee-breach-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Beaver_LS_SAConn p01 <!-- route: Beaver_LS_SAConn.prj 01 --><!-- profile: beaver-storage-connection-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Ungaged_area p02 <!-- route: Ungaged_area.prj 02 --><!-- profile: ungaged-area-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Ungaged_area p03 <!-- route: Ungaged_area.prj 03 --><!-- profile: ungaged-area-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| UnsteadyEncroachment p02 <!-- route: UnsteadyEncroachment.prj 02 --><!-- profile: beaver-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| UnsteadyEncroachment p03 <!-- route: UnsteadyEncroachment.prj 03 --><!-- profile: stock-encroachment-7.0.2-1d-p03 --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Chippewa_2D p02 <!-- route: Chippewa_2D.prj 02 --><!-- profile: chippewa-sediment --> | 7.0.2 | 8 (archived) | equivalent-under-allowlist | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Weise p01 <!-- route: Weise.prj 01 --><!-- profile: weise-7.0.2-sediment --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BaldEagleCrkMulti2D p01 <!-- route: BaldEagleDamBrk.prj 01 --><!-- profile: bald-eagle-g01-storage --> | 7.0.2 | 8 (archived); 1 (one-core capture) | bitwise | `input.fingerprint` (the stock g01 cache lacks solver-node and weir tables) | `86cbe4315449487759850dc29f286d40322c7f351031cb941f0882fb00f94a92` (one core, replay `compare.json`, Linux CI binary); `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` (archived, 8 cores) |
| BaldEagleCrkMulti2D p02 <!-- route: BaldEagleDamBrk.prj 02 --><!-- profile: bald-eagle-g01-storage --> | 7.0.2 | 8 (archived); 1 (one-core capture) | bitwise | `input.fingerprint` (the stock g01 cache) | `d48ca0cfde651fb88657a4c00b8f9713eb20108e681d776c3f89eed2f9adc13a` (one core, replay `compare.json`, Linux CI binary); `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` (archived, 8 cores) |
| BaldEagleCrkMulti2D p03 <!-- route: BaldEagleDamBrk.prj 03 --><!-- profile: bald-eagle-7.0.1-breach --> | 7.0.2 | 1 (one-core capture); 8 (archived): refused | bitwise on one core (Linux and Windows replays) | `input.fingerprint` (the distributed g09 cache) | one core, replay `compare.json` `f20d154f8fc9350bff4370574337937dee0160b74fe3d5a6248c6a26adf05a9b` (Linux), `2000ec43d707522af541a0bd5fc1af2efd286aa5deb21801be287ebd6df86da9` (Windows); the archived 8-core stock row is refused with `input.fingerprint` (no 8-core comparison)
| BaldEagleCrkMulti2D p04 <!-- route: BaldEagleDamBrk.prj 04 --><!-- profile: bald-eagle-g01-storage --> | 7.0.2 | 8 (archived); 1 (one-core capture) | bitwise | `input.fingerprint` | `f676f30ed474564e522e4cab17e64102b9fcaa405b4eea699d9095c8bff1c460` (one core, replay `compare.json`, Linux CI binary); `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` (archived, 8 cores) |
| BaldEagleCrkMulti2D p05 <!-- route: BaldEagleDamBrk.prj 05 --><!-- profile: bald-eagle-7.0.2-g03-p05 --> | 7.0.2 | 8 (archived); 1 (one-core capture) | bitwise | `input.fingerprint` | `a63a040acf9475ddafabe7ec939d00360c05c56e0618f834f495491472c35e8e` (one core, replay `compare.json`, Linux CI binary); `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` (archived, 8 cores) |
| BaldEagleCrkMulti2D p06 <!-- route: BaldEagleDamBrk.prj 06 --><!-- profile: bald-eagle-7.0.1-dry-control --><!-- profile: bald-eagle-7.0.1-dss6 --> | 7.0.2 | 1 (one-core capture); 8 (archived): refused | one core: bitwise on Windows; on Linux, equivalent except two listed precipitation-weight datasets: `Cell Weights` (1 value, largest difference 1.16e-10) and `Face Weights` (2 values, largest difference 5.8e-11) under `/Event Conditions/Meteorology/Precipitation/2D Flow Areas/BaldEagleCr/` (the Linux replay reports `different`, the expected Linux result) | `input.fingerprint` (g09 cache or DSS6 file); `build.dss_feature` | one core, replay `compare.json` `dd51a56ae82cb4a9f7b871cb5e3cbbebb1e67c05bd45dd983581a42a80e48ced` (Linux), `6774b550c9b1493f73ca42b599127c22b7863e265584b6ab58ad25ce6642d6ee` (Windows); the archived 8-core stock row is refused with `input.fingerprint` (no 8-core comparison)
| BaldEagleCrkMulti2D p13 <!-- route: BaldEagleDamBrk.prj 13 --><!-- profile: bald-eagle-7.0.2-g06-p13 --> | 7.0.2 | 8 (archived); 1 (one-core capture) | bitwise | `input.fingerprint`; `build.dss_feature` | `42df927fee7785acd83e3aebc33c1c342c3a34b958c44799f087e7ece76f40c6` (one core, replay `compare.json`, Linux CI binary); `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` (archived, 8 cores) |
| BaldEagleCrkMulti2D p15 <!-- route: BaldEagleDamBrk.prj 15 --><!-- profile: bald-eagle-7.0.2-g08-p15 --> | 7.0.2 | 8 (archived); 1 (one-core capture) | bitwise | `input.fingerprint` | `37a9b736a1e8791a28189a72321449bdab0ee8bbbb446adda5768fae7d102992` (one core, replay `compare.json`, Linux CI binary); `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` (archived, 8 cores) |
| BaldEagleCrkMulti2D p17 <!-- route: BaldEagleDamBrk.prj 17 --><!-- profile: bald-eagle-7.0.2-g10-p17 --> | 7.0.2 | 8 (archived); 1 (one-core capture) | bitwise | `input.fingerprint`; `build.dss_feature` | `bb92bd20e88707ede333e9facf0d3df91824b1c0246b7fcb7df6fe06d2bbadaa` (one core, replay `compare.json`, Linux CI binary); `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` (archived, 8 cores) |
| BaldEagleCrkMulti2D p18 <!-- route: BaldEagleDamBrk.prj 18 --><!-- profile: bald-eagle-7.0.2-g11-p18 --> | 7.0.2 | 8 (archived); 1 (one-core capture) | bitwise | `input.fingerprint` | `67f669bbd38d1c2173335a388d3d0d5d0fecedd8741ee7f222b3ad13a88ac642` (one core, replay `compare.json`, Linux CI binary); `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` (archived, 8 cores) |
| BaldEagleCrkMulti2D p19 <!-- route: BaldEagleDamBrk.prj 19 --><!-- profile: bald-eagle-g01-storage --> | 7.0.2 | 8 (archived); 1 (one-core capture) | bitwise | `input.fingerprint` | `98bb9139a8c94c95500569585da492bec1d1bba3f696f5b3f12645c266430cbf` (one core, replay `compare.json`, Linux CI binary); `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` (archived, 8 cores) |
| Muncie p01 <!-- route: Muncie.prj 01 --><!-- profile: muncie-mixed-1d-2d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Muncie p03 <!-- route: Muncie.prj 03 --><!-- profile: muncie-mixed-1d-2d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Muncie p04 <!-- route: Muncie.prj 04 --><!-- profile: muncie-mixed-1d-2d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Diamond p01 <!-- route: Diamond.prj 01 --><!-- profile: diamond-7.0.2-1d-p01 --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| InlineStructureE p01 <!-- route: InlineStructureE.prj 01 --><!-- profile: stock-connected-gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| ModPulsRoutingTes p03 <!-- route: ModPulsRoutingTes.prj 03 --><!-- profile: modpuls-rating-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| ModPulsRoutingTes p06 <!-- route: ModPulsRoutingTes.prj 06 --><!-- profile: modpuls-rating-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| HagerLatWeir p06 <!-- route: HagerLatWeir.prj 06 --><!-- profile: hager-lateral-weir-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| HagerLatWeir p07 <!-- route: HagerLatWeir.prj 07 --><!-- profile: hager-lateral-weir-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| HagerLatWeir p08 <!-- route: HagerLatWeir.prj 08 --><!-- profile: hager-lateral-weir-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Overflow p01 <!-- route: Overflow.prj 01 --><!-- profile: overflow-gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Overflow p02 <!-- route: Overflow.prj 02 --><!-- profile: overflow-gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Overflow p03 <!-- route: Overflow.prj 03 --><!-- profile: overflow-gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Overflow p04 <!-- route: Overflow.prj 04 --><!-- profile: overflow-gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Overflow p05 <!-- route: Overflow.prj 05 --><!-- profile: overflow-complex-gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Overflow p06 <!-- route: Overflow.prj 06 --><!-- profile: overflow-gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Overflow p07 <!-- route: Overflow.prj 07 --><!-- profile: overflow-gates-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| BeaverSALeak p01 <!-- route: BeaverSALeak.prj 01 --><!-- profile: beaver-crossings-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| GroundwaterInterac p01 <!-- route: GroundwaterInterac.prj 01 --><!-- profile: groundwater-interaction-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| GroundwaterInterac p02 <!-- route: GroundwaterInterac.prj 02 --><!-- profile: groundwater-interaction-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| OrleansEx p02 <!-- route: OrleansEx.prj 02 --><!-- profile: orleans-7.0.2-1d-p02 --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Manning'snCalibra p01 <!-- route: Manning'snCalibra.prj 01 --><!-- profile: stock-mannings-calibration-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Manning'snCalibra p02 <!-- route: Manning'snCalibra.prj 02 --><!-- profile: stock-mannings-calibration-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Manning'snCalibra p03 <!-- route: Manning'snCalibra.prj 03 --><!-- profile: stock-mannings-calibration-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Manning'snCalibra p04 <!-- route: Manning'snCalibra.prj 04 --><!-- profile: stock-mannings-calibration-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Manning'snCalibra p05 <!-- route: Manning'snCalibra.prj 05 --><!-- profile: stock-mannings-calibration-7.0.2-1d --> | 7.0.2 | 8 (archived) | bitwise | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| DavisStormSystem p02 <!-- route: DavisStormSystem.prj 02 --><!-- profile: davis-pipe-network --> | 7.0.2 | 8 (archived) | equivalent-under-allowlist (equivalent except eight listed attributes, [below](#davisstormsystem-p02)) | `input.fingerprint`, `input.revision` | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Steady (`.fNN`) and quasi-unsteady (`.qNN`) plans in any project | any | n/a | refused | `profile.unqualified` | unmeasured |
| Any other project or plan without a qualified profile | any | n/a | refused | `profile.unqualified` | unmeasured |

### DavisStormSystem p02

**Equivalent except eight listed attributes.** The row was measured on the stock-distributed geometry
cache, `DavisStormSystem.g02.hdf` with SHA-256 `3f33130c132dbad603236de7f2448cfbe4c0fc8303f80fbbee025cc5e29fc65d`.
The built plan HDF differs from the native handoff in these eight attribute values, all cache time
stamps, and nothing else (191 datasets, no payload, structure, link or storage difference; `.b02` and `.x02`
byte-identical to the native):

| Object | Attributes |
| --- | --- |
| `/Geometry/2D Flow Areas/DS Channel` | `Data Date`, `Property Tables Last Computed`, `Terrain File Date` |
| `/Geometry/2D Flow Areas/area2` | `Data Date`, `Property Tables Last Computed`, `Terrain File Date` |
| `/Geometry/Pipe Networks/Davis` | `Data Date`, `Property Tables Last Computed` |

The replay row lists exactly these eight and applies them only while the staged `g02.hdf` has the SHA-256
above, so the exceptions belong to this row and to that file. A ninth differing attribute, or any other
geometry cache, is a difference (tests in `harness/test_replay_rows.py`). A cache that carries the native's
own stamps (`g02.hdf` `8b7aa2c2…`, the native stage's own file) compared bitwise, with the three default
exceptions only. Replay comparisons on the Linux CI binary: stock-distributed cache `3fe81916…` (eight differences,
all within the list), native-stamp cache `355ba6b1…` (equivalent, none beyond the defaults); both are replay
`compare.json` files named in the [evidence index](#evidence-index).

### Klawitter (HEC-RAS 2D tutorial project)

Source: the HEC Klawitter 2D tutorial project (HEC download).

| Model / plan | HEC-RAS | Ref. cores | Tier | Refused (key) | Evidence SHA-256 |
| --- | --- | --- | --- | --- | --- |
| Klawitter p01 <!-- route: KLW_2D.prj 01 --><!-- profile: klawitter-dss7 --> | 7.0.2 | unrecorded | bitwise | `input.fingerprint`, `input.revision`; `build.dss_feature` (DSS7 inputs) | `b22710dd24148fb95c81d77d39010ad468ebc092ac5c642e97131b48ff277f85` |

## Ether Hollow

Source: CLB's own build of a small 2D debris-flow project (one flow area, one inflow and one normal-depth
boundary, a precipitation hydrograph). The pinned input files are CLB's own build. They are not the
inputs of the public RAS Commander Ether Hollow template or of the post-fire debris-flow notebook
(example 319): the pinned project, plan, geometry and flow text do not hash-match the template files that were
compared (the 7.0 and 6.6 template projects), and this row makes no claim about the template. The comparisons ran on the retained capture directories whose
source files hash to the engine's pins (project `1227955d…`, plan `d341ef9e…`, geometry `95da572f…`,
flow `a338cad1…`; the 7.0.1 geometry cache `19d81c0d…`). The receipts themselves do not record those input hashes.
The link between a receipt and the pins is the retained capture directory it names.

| Model / plan | HEC-RAS | Ref. cores | Tier | Refused (key) | Evidence SHA-256 |
| --- | --- | --- | --- | --- | --- |
| Ether Hollow p01 <!-- route: EtherHollow.prj 01 --><!-- profile: ether-hollow-7.0.1-inline --> | 7.0.1 | unrecorded | bitwise | `input.fingerprint`, `input.revision` (the flow text may differ only as listed under [admitted plan-text forms](#admitted-plan-text-forms)) | `94a90ce421b49fa7970220042b151a3a1c3b3f3bebe61de1934a61825bf9d5dd` |
| Ether Hollow p01 (7.0.2 refreshed geometry cache) | 7.0.2 | unrecorded | bitwise | `input.fingerprint`, `input.revision`; the 7.0.2 geometry payload fingerprint must match | `d4110bd51f7ca119e2a34d09b93d89476cfe10d12b1973d042360340851c6cff` |

The 7.0.1 tier is the re-comparison of the original capture's artifacts under the current three default
metadata exceptions (the first comparison of the same artifacts, `6212d231…`, predates `Geometry Time` among the
defaults and reported one difference there). All 95 datasets and both sidecars matched in each row. The 7.0.2 row
has a second receipt of the same inputs against a re-read native geometry cache (`c2175627…`).

## USGS ScienceBase models

Sources: USGS ScienceBase item `631405b1d34e36012efa2e6c` (Lago El Guineo, Puerto Rico; USGS Scientific Investigations Report 2016-5070)
for the Rio Toro Negro projects; the USGS data release [One- and two-dimensional hydraulic models for the Siletz River, Oregon](https://www.usgs.gov/data/one-and-two-dimensional-hydraulic-models-siletz-river-oregon);
the USGS catalog for the Cayuga Inlet, Silver Creek and Kalamazoo models.

| Model / plan | HEC-RAS | Ref. cores | Tier | Refused (key) | Evidence SHA-256 |
| --- | --- | --- | --- | --- | --- |
| Rio Toro Negro Lower Reach p08 (Sunny Day, u09, g01; 1D restart) <!-- route: ToroNegroLowerReach.prj 08 --><!-- profile: sciencebase-toro-negro-lower-7.0.2-1d-restart --> | 7.0.2 | 8 (automatic) | bitwise | `input.fingerprint`, `input.revision`; every other Toro Negro Lower plan: `profile.unqualified` | `56ff07ea4e7cbb16349df6c9092ae0cfb5744eb728efc327e63d09cc60e09097` (comparison); `588c71005e0da65b014b466a38578eed722ba08948426fcf1bafefc6c3cc1014` (qualification) |
| Rio Toro Negro Upper Reach p05 (g01, u04; inline gate) <!-- route: RioToroNegroUpperReach.prj 05 --><!-- profile: sciencebase-toro-negro-upper-7.0.2-1d --> | 7.0.2 | 1 | bitwise (one witness, no controls) | `input.fingerprint`, `input.revision`; `profile.pending_native` when a pin is unrecorded | `7c813f4f05534d69b1c450defcd4e87373577b152641352b9f666c5101fb877b` |
| Siletz River p08 <!-- route: Siletz_2D.prj 08 --><!-- profile: siletz --> | 7.0.1 | unrecorded | bitwise (regression case; not requalified at 7.0.2) | `input.fingerprint`, `input.revision` | `a3a617b3246d3f2363906bccef11e9c4410c8717caf6cf852e262fc20713a095` |
| Cayuga Inlet p12 | 7.0.2 | n/a | refused | `profile.unqualified` (HEC-RAS 7.0.2 rejects three authored lateral-weir stationing discrepancies) | unmeasured |
| Silver Creek at Scott AFB p07 | n/a | n/a | refused | `profile.unqualified` (preflight only) | unmeasured |
| Kalamazoo p44 | n/a | n/a | refused | `profile.unqualified` (international-foot source, screened out) | unmeasured |

## LWI models

Source: LWI (Louisiana Watershed Initiative) public models. Model names, tiers and receipt hashes appear here;
model files and data do not.

| Model / plan | HEC-RAS | Ref. cores | Tier | Refused (key) | Evidence SHA-256 |
| --- | --- | --- | --- | --- | --- |
| LWI West Fork Calcasieu p01 | n/a | n/a | refused | `profile.unqualified` (component evidence only) | unmeasured |
| LWI Upper Calcasieu p06 | n/a | n/a | refused | `profile.unqualified` (component evidence only) | unmeasured |

## FEMA eBFE and BLE models

<!-- ebfe-rows:start -->
Source: FEMA eBFE and BLE (Estimated and Base Level Engineering) study data. This block carries model and
plan names, versions, tiers, refusal keys and receipt hashes only, and implies no FEMA or HEC endorsement.

| Model / plan | HEC-RAS | Ref. cores | Tier | Refused (key) | Evidence SHA-256 |
| --- | --- | --- | --- | --- | --- |
| Amite WA2 p01 <!-- route: WA2.prj 01 --><!-- profile: wa2-7.0.1-dss6 --> | 7.0.1 | unrecorded | bitwise (regression case; not requalified at 7.0.2) | `input.fingerprint`, `input.revision`; `build.dss_feature` (DSS6 inputs) | `54decaffdbe98a2f458b06df4f9adb811824948db298a07ec85a9e75b6a7b5b9` |
| Amite WA3 p01 (same-area 2D) <!-- profile: wa3-7.0.2-dss6 --> | 7.0.2 | 1 | equivalent-under-allowlist (default allowlist; single witness) | `input.fingerprint`, `input.revision`; `build.dss_feature` (DSS6 inputs); `profile.unqualified` for any other input; requires `--cores 1 --frozen-geometry-ledger` | `46ecd8bb48e11146c44a7344fca6795b0b4f6f165c71a922ce46b2b8ee2f91a6` (L1 compare report) |
| Amite WA5 p01 | n/a | n/a | refused | `profile.unqualified` (retained native files stop at early plan staging) | unmeasured |
| Upper Guadalupe UPGU1 p01 (Region 6 BLE) | n/a | n/a | refused | `profile.unqualified` (component evidence only) | unmeasured |
| Bosque BLE p02 | n/a | n/a | refused | `profile.unqualified` (retained native files stop at early plan staging) | unmeasured |
| Pedernales eBFE (steady) | n/a | n/a | refused | `profile.unqualified` (steady plan; rejection control) | unmeasured |
| Denton BLE (steady) | n/a | n/a | refused | `profile.unqualified` (steady plan; rejection control) | unmeasured |

Amite WA3 p01 (`wa3-7.0.2-dss6`) is recorded in the table above. Its tier is
`equivalent-under-allowlist` under the default allowlist only (no scoped exception and no `container_only`
entry): the build matched the one-core capture on 130 datasets, and `.b01` and `.x01` are byte-identical. It is
one witness with no control run.
<!-- ebfe-rows:end -->

## Geometry written by fast-preprocess 0.2.0

fast-preprocess 0.2.0 (`ras-preprocess build-hdf`; published release `v0.2.0`, source commit `87e5fec5`,
the Linux wheel's `ras-preprocess` binary `85a1ac78…`) writes a geometry HDF with the root
attribute `ras-commander Producer`. The engine admits such a file on the plain route only. The
frozen-geometry ledger route refuses it, because that route matches the SHA-256 of the compiled file
against a native file, and the fast-preprocess file has a different SHA-256 (key
`one_core.frozen_geometry_pin`, measured on every case below that wrote a file). The ledger lists native
HEC-RAS caches that fast-preprocess was verified against; it does not list fast-preprocess output.

**Admission rule.** A geometry HDF is admitted when its normalised content equals the profile's pinned
native cache after ignoring exactly two things: the root attribute `ras-commander Producer`, and the
stamps the profile already masks. Anything else is refused. The attribute is never evidence and its
value is never read: content alone decides. A file is recorded as fast-preprocess-sourced
(`geometry_source` in the build report) only when the attribute is present and removing it was needed
for the content to match; every other build records `native`. A second unknown root attribute, a changed
dataset value, a missing or extra dataset or group, and the attribute on any group other than the root
are all refused.

**What the output carries.** The plan HDF carries the per-area stamps of the geometry file it was given,
as it does for a native cache whose stamps differ from the pinned file (the provenance-masked rows). On
Bald Eagle p18 the fast-preprocess geometry differs from native in exactly eight per-area stamps (four on
each of two areas). The built plan HDF carries those eight values of the fast-preprocess geometry and none
of the native values; a direct read of the built `.p18.tmp.hdf` shows it (retained read, in the
[evidence index](#evidence-index)).

**Tiers on this page.** `bitwise` and `equivalent-under-allowlist` are separate tiers, and a row says
which it reached. A `bitwise` row differs from the native handoff in nothing but the three default
exceptions. An `equivalent-under-allowlist` row ("equivalent except listed time stamps") differs in the
attributes its row lists and nothing else. `harness/compare_bundle.py` accepts four per-area attributes only
when the build report says `geometry_source` is `fast-preprocess`: `Land Cover Date Last Modified`,
`Land Cover File Date`, `Property Tables Last Computed` and `Terrain File Date`, on the direct child
groups of `/Geometry/2D Flow Areas` of the plan HDF, and only as a value difference (their payloads
stay bitwise). The default allowlist for native builds is unchanged. Every row below names the
fast-preprocess release it was measured with.

Only the rows in the first table are accepted. Every other geometry written by fast-preprocess is
refused, as the second table shows for the cases that were run. The measurements used the published
fast-preprocess v0.2.0 (`87e5fec5`, Linux wheel binary, `--local-tz UTC`), HEC-RAS 7.0.2 native handoffs
with 8 reference cores, and the HEC-RAS 7.0.2 example archive. An earlier build (`3131c36`) gave the same
result for every case in both tables. A 2D geometry needs a mesh HDF as input (`--mesh-hdf`); the 2D
evidence used a mesh extracted from the native compiled geometry of the same geometry number with
fast-preprocess's `cold_chain_hdf.py extract`. See [usage.md](usage.md#geometry-written-by-fast-preprocess).

Accepted rows (HEC-RAS 7.0.2, 8 reference cores, fast-preprocess v0.2.0 `87e5fec5`). The evidence column
gives the SHA-256 of the geometry comparison against the native cache and of the bundle comparison against
the native handoff.

| Model / plan | Geometry | Mesh | Tier | Refused (key) | Evidence SHA-256 |
| --- | --- | --- | --- | --- | --- |
| ContExp p01 <!-- fp-chain: ContExp.prj 01 --> | g01 | none (1D) | bitwise | none | geometry `b30a7981abe342839706bc5f894991efe053c449c55fc0b07f3ddf55f162dcd3`; bundle `0d74f6d71e3dfd6a2ae6b9504c819a771c3ff715e1d9b70267e1c003b829dea7`; replay `compare.json` `5fa6e086fada99c470b3c8e4c062f11d71451f1d21675dd572b2b0c7c95bb66c` |
| ContExp p03 <!-- fp-chain: ContExp.prj 03 --> | g02 | none (1D) | bitwise | none | geometry `b19732b1fa89a75cd6d00b493da0c8d17db817154ee57e61d7fe710f20dc3305`; bundle `ce705e5b396a61de038f30ce4fc0296d639cf3740b0e47f183e6bbf6b930eb4b`; replay `compare.json` `2ffe34872eadadbb078c2b771f825b59cfba59008f7a3e29d386cf797288a8c5` |
| ContExp p04 <!-- fp-chain: ContExp.prj 04 --> | g03 | none (1D) | bitwise | none | geometry `2bfa7e61819ff13d43b89409e51505680aa9ab2c2ee5645a400900110442bf13`; bundle `c4418c0dca278b850a44b48f8946800ee9aa8a2fca20f9ac0f833f9824a9b87b`; replay `compare.json` `6d05ec451ddbdf296935819a1c2350c5526079c444b143bc1ec56bd7457ccc76` |
| ModPulsRoutingTes p03 <!-- fp-chain: ModPulsRoutingTes.prj 03 --> | g02 | none (1D) | bitwise | none | geometry `06f76520af03ef70c18f4456e8d21ab581bc1e2ee4ac95638dcbd326ba08d8bc`; bundle `a09baa361d7c1fcb3ea7000a2f0cb16c27a7df6968b73aec8c6ee934a1e4d873`; replay `compare.json` `ee96cebc08adc66cbe86a4569e3ecbe31802cb4ec7609dad2bf20b353c6ec06d` |
| ModPulsRoutingTes p06 <!-- fp-chain: ModPulsRoutingTes.prj 06 --> | g03 | none (1D) | bitwise | none | geometry `eb599ca43cc45f4466a80ebfe2090e72c8dff945d161cb5215b459821dbce7ab`; bundle `63a086d82ba9ff7cb3b0d084f041faf0d22cbf8a5cc19d0a29bfa2910adf9f45`; replay `compare.json` `31045fe9d39eddcb6d70c6a69abb64fa82be289bdf4a67977b30ec892f1c9987` |
| HagerLatWeir p07 <!-- fp-chain: HagerLatWeir.prj 07 --> | g04 | none (1D) | bitwise | none | geometry `a150aa770b6d05b81bdca75bdcadc1063798734dd4099dca7d75caf10f4178ea`; bundle `13423b4bd00e36a62599617192c56b37abe04fe1683f2f82e8b50b941dcf1a51`; replay `compare.json` `b9ce5cf4635c5605432bb74c5cf9058e503855dee7f6ba7781666562248d9867` |
| BaldEagleDamBrk p18 <!-- fp-chain: BaldEagleDamBrk.prj 18 --> | g11 | extracted from the native g11 (`7e22efa69a6a559911ba19c65e9c24b03b8032b3b35098e9e33e1cf5132a2f17`) | equivalent-under-allowlist: equivalent except eight listed per-area time stamps (`Land Cover Date Last Modified`, `Land Cover File Date`, `Property Tables Last Computed`, `Terrain File Date`, each on `BaldEagleCr` and `Upper 2D Area`); 0 other differences; payloads bitwise | none | geometry `3a0290ba87cdb414b5c36f0d8db6f78ffc85d9d9f436ff907836e7dc2057383b`; bundle `47854019ad7a16f7798a5e98f1b4163729970ed68fcbd17665fd2e27d13936ce`; replay `compare.json` `2d1f8fcc0feb9dea00b75ccddd424a30787a2e8b7d5fdf4117e9624ce622e404` |

For the six 1D rows the fast-preprocess geometry differs from native in the root `ras-commander Producer`
attribute and `Geometry Time` only (80 to 101 datasets per row, no payload difference). For p18 the
differences are those two, plus the eight stamps (151 datasets, no payload difference). The same plans
built from the native cache were compared in the same run, so each row has a native control.

Cases that were run and are refused or not measured, by plan. The result is what `fast-precompute
capabilities` reported for the fast-preprocess file, or the refusal fast-preprocess itself gave. No
exception was added for any of them.

| Case | Key | Reason, in plain words |
| --- | --- | --- |
| BaldEagleDamBrk p04 (g13), native mesh | `input.fingerprint` | The profile does not yet allow the time stamps fast-preprocess writes. The datasets match native; the root `ras-commander Producer` attribute, `Geometry Time` and four per-area stamps differ. |
| BaldEagleDamBrk p19 (g12), native mesh | `input.fingerprint` | The same: the profile does not yet allow those time stamps. |
| BaldEagleDamBrk p02 (g01), native mesh | `profile.unqualified` | The same stamp differences, and the g01 source-revision check also fails on the fast-preprocess file. |
| BaldEagleDamBrk p03 and p06 (g09), native mesh | `input.fingerprint` | The profile does not allow what fast-preprocess writes here: its file omits 11 datasets and the infiltration and percent-impervious attributes the native file carries (22 attribute differences). The native stock g09 cache is also refused on the archived 8-core route. |
| Weise p01 (g08), native mesh | `input.fingerprint` | The profile does not allow what fast-preprocess writes here: its file omits 3 datasets and the sediment and soil attributes the native file carries. |
| BaldEagleDamBrk p05 (g03) | not measured | fast-preprocess refused the input: `Highway 120: connection is outside the authored gated 2D weir layout`. |
| Chippewa_2D p02 | not measured | fast-preprocess refused the input: the project file `MMC_Projection.prj` was not found in the archive layout used. No retry was run. |
| Muncie p03 and p04 | not measured | fast-preprocess refused the input: `choose an unambiguous terrain with --terrain`. No retry was run. |
| BaldEagleDamBrk p18 (g11), mesh made by fast-mesh 0.1.1 | unmeasured | fast-preprocess's `build-hdf` refused the mesh envelope version the fast-mesh 0.1.1 mesh carries (`/: unexpected mesh envelope File Version "HEC-RAS 7.0.1 June 2026"`) and wrote nothing. This is a measurement of the combination, not a claim about either tool. It is not a 0.1.0 item. |
| Any case above that wrote a file, ledger route (`--cores 1` with the ledger) | `one_core.frozen_geometry_pin` | The ledger lists native caches by SHA-256 and does not list fast-preprocess output. |

Wider time-stamp masks for the refused profiles are planned for 0.1.1, each with a native comparison for
every row it would admit ([known-gaps.md](known-gaps.md#open-after-010)). No mask is added in 0.1.0.

Not measured: the 11 BaldEagleCrkMulti2D one-core rows on fast-preprocess geometry (the p18 row above
used an 8-core native handoff), the other plans of the 92 stock plans, and any geometry that
fast-preprocess did not write. fast-preprocess also wrote 1D geometries for plans that have no engine
profile (for example ContExp p02 and ModPulsRoutingTes p04); the engine refuses those plans for that
reason, not because of the geometry source.

## Admitted plan-text forms

These entries admit an input form for an existing profile. They add no row and no tier.

| Form | Profiles | Evidence |
| --- | --- | --- |
| HEC-RAS 6.x diffusion-wave turbulence block (`UNET D2 Equation=0`, `Turbulence Formulation=None`, three eddy values set). Recorded in the build receipt as `plan_text_turbulence`, never folded into a numeric | Same-area 2D profiles (Amite WA2, Amite WA3) | Attribute-level only. The plan HDF always carries `None` and `0.0`, as native results do for the same text. No solve was run, and no retained receipt hash backs the native-result inspection: **unmeasured**. The 6.x form, and the claim that the solver ignores the plan-text eddy values, are **assumptions**: no HEC-RAS comparison carries a 6.x block. The `None` and `0.0` values themselves are confirmed for plans without eddy values by the WA2 and WA3 comparisons in the evidence index. See [known-gaps.md](known-gaps.md#eddy-viscosity-and-turbulence-in-same-area-diffusion-wave-plans) |
| Ether Hollow flow text: the fifth one-minute inflow ordinate (1.94 to 2.94 cfs) or the normal-depth slope (0.08621 to 0.09), and nothing else. A change to any other flow value, or to the normal-depth flag, is refused | Ether Hollow p01 (7.0.1) | Each variation matched a native 7.0.1 pre-solve handoff: fifth ordinate `5a4d988074da4b56f7c6fb2999c84cf25194219fdf3bd1d5ebe936794ded8494`, slope `17df33442555d3d4a79e3de19f22e4e47c621f374d348c59c206adef4d6b614c`. Each receipt also records a refused control |

## Evidence index

SHA-256 of each retained file that this documentation cites. The files are held by the maintainers and
are not published. A hash identifies the exact file that was read. It is not a comparison by itself.

| Evidence | Covers | SHA-256 |
| --- | --- | --- |
| Stock qualification ledger (CSV, 154 registered plan records, 92 unsteady plans with `qualification_state` exact) | All 92 HEC example rows, except that the 8-core rows of BaldEagleCrkMulti2D p03 and p06 are not claimed (refused with `input.fingerprint`) | `58fce9b6ea8f66e46fa7b8a0f876336231d0b5974e7cc260504f1180d403256f` |
| Stock archive core-count audit (JSON, 154 rows) | The "8 (archived)" reference core counts of the 92 plans | `6c3345cdee26f5b7549013c511d64a2f13ddddfe3b5977bcfb02d6b3580f277b` |
| BaldEagleCrkMulti2D one-core replay `compare.json` files (one per plan, from the committed manifest rows, Linux CI binary; the hash of each is in its row above) | The 11 one-core rows | per-row hashes in the rows above |
| Final replay summary (JSON, 117 manifest rows on the Linux CI archive `48a133e6…`; its `ras-commander-fast-precompute` binary `c983c2b3…`) | Replay results quoted on this page | `724eff3b8272202d9be121b0884dac150c0f914bfed92903fd1e6d02e7eb9996` |
| BaldEagleCrkMulti2D one-core Windows replay summary (JSON, the 11 one-core manifest rows on the Windows CI binary `fast-precompute.exe` `636eacd2…`, writer `b53f5afd…`; 11 equivalent) | The Windows results of the 11 one-core rows | `d273870059c556b76de1644ebc4868fd8a9b742751d7e05abc903c4027187fb7` |
| Six-plan stock regression and BaldEagle 11-plan replay (JSON) | Release regression replay | `67727204e3683c071bd753c328ed7d7aec914ff8c296e6b37df35c5cce5d0816` |
| Klawitter p01 comparison | Klawitter row | `b22710dd24148fb95c81d77d39010ad468ebc092ac5c642e97131b48ff277f85` |
| Rio Toro Negro Lower p08 comparison | Lower p08 row | `56ff07ea4e7cbb16349df6c9092ae0cfb5744eb728efc327e63d09cc60e09097` |
| Rio Toro Negro Lower p08 qualification | Lower p08 row | `588c71005e0da65b014b466a38578eed722ba08948426fcf1bafefc6c3cc1014` |
| Rio Toro Negro Lower p08 rejection controls (JSON lines) | Lower p08 controls | `76850cc680a38983cf3d5b9bb603311d7279838518ad266b363a123467c82a21` |
| Rio Toro Negro Lower p08 workspace replay | Lower p08 replay | `d1a81ae5ae36f83a12d41ee6870f15dba5177ca0871f93234610216ac15d899b` |
| Rio Toro Negro Upper p05 parity report | Upper p05 row | `7c813f4f05534d69b1c450defcd4e87373577b152641352b9f666c5101fb877b` |
| Siletz River p08 comparison | Siletz row | `a3a617b3246d3f2363906bccef11e9c4410c8717caf6cf852e262fc20713a095` |
| Amite WA2 p01 comparison | WA2 row | `54decaffdbe98a2f458b06df4f9adb811824948db298a07ec85a9e75b6a7b5b9` |
| Amite WA3 p01 L1 compare report | WA3 row | `46ecd8bb48e11146c44a7344fca6795b0b4f6f165c71a922ce46b2b8ee2f91a6` |
| Ether Hollow p01 7.0.1 re-comparison (JSON) | Ether Hollow 7.0.1 row | `94a90ce421b49fa7970220042b151a3a1c3b3f3bebe61de1934a61825bf9d5dd` |
| Ether Hollow p01 7.0.1 original comparison (JSON) | Ether Hollow 7.0.1 row (superseded by the re-comparison) | `6212d23129ca92f97cdd268b60bb5b4586beaf8554c6517353202a8909d0f2a9` |
| Ether Hollow p01 7.0.2 comparison (JSON) | Ether Hollow 7.0.2 row | `d4110bd51f7ca119e2a34d09b93d89476cfe10d12b1973d042360340851c6cff` |
| Ether Hollow p01 7.0.2 re-read comparison (JSON) | Ether Hollow 7.0.2 row | `c217562722af7dd2ad4773c89b53a2c4e155da6161a28c9527137fea8f57fc65` |
| Ether Hollow p01 fifth-inflow variation comparison (JSON) | Admitted plan-text forms | `5a4d988074da4b56f7c6fb2999c84cf25194219fdf3bd1d5ebe936794ded8494` |
| Ether Hollow p01 normal-depth slope variation comparison (JSON) | Admitted plan-text forms | `17df33442555d3d4a79e3de19f22e4e47c621f374d348c59c206adef4d6b614c` |
| Qualification record, narrative (Markdown; not a comparison receipt) | Context for the stock and 7.0.2 sections of validation.md | `93eeaf49d2bbb4ba392a276d9cb861c073cf9c6df9fef208b21235e65810b7a7` |
| Implementation record, narrative (Markdown; not a comparison receipt) | Context for the Toro Negro Lower p08 entry | `86f472a2868d30eb9a2dbc619c8335b365317b3027b79b8dd334caba00f2a108` |
| fast-preprocess 0.2.0 frozen-geometry ledger (JSON, 70 rows, LF) | The ledger pinned by the one-core frozen-geometry routes (`QUALIFIED_LEDGER_SHA256S`) | `9207e4be16511752f7a6c482a097dcb60a11bdbb1c1959b4b471f440147dd3c6` |
| fast-preprocess to fast-precompute chain summary with fast-preprocess v0.2.0 (JSON, 18 cases: geometry and bundle comparison, capabilities keys and refusals) | [Geometry written by fast-preprocess 0.2.0](#geometry-written-by-fast-preprocess-020) | `647296679657b475dd2b969002cb6dc4ce335012f432ca67b44a07a5bcb63842` |
| Same chain measured with an earlier fast-preprocess build (`3131c36`; JSON, 18 cases) | The same results for every case | `5bd6aae057d9763786e53a22a2d9d575c8119f3be6ae8dd2d0825bb8ec86a750` |
| fast-preprocess v0.2.0 release (source commit `87e5fec5`): `SHA256SUMS`, Linux wheel, the wheel's `ras-preprocess` binary | The build that wrote every geometry in that section | `SHA256SUMS` `2533b1bae9e0f56f35587c7cc93146dd49da9df46497f35048d1de5a3d5634b1`; wheel `e269cbcb2be5c90c941f8aaa89c59ead6f6458a0fcc5f12efad55fe9255efe02`; binary `85a1ac78a6cec8eb37330c6343e4ed80ad185ef23c2f37c1d0037111dc72bccb` |
| Bald Eagle p18 built-plan stamp read (JSON; the eight per-area stamps of the native geometry, the fast-preprocess geometry and each built plan HDF) | The "what the output carries" statement | `f193cee5b0bc622d989961a4165b3b104aa85683bc3866132532b28ca9a9793d` |
| Davis p02 replay comparisons on the Linux CI binary (JSON): stock-distributed cache and native-stamp cache | The Davis p02 section | `3fe8191695c73d6a85de6c2a28fc4c9b035e7a4609c4b50796fec015f974890d` (default exceptions only: eight differences reported); `355ba6b1898c9bdaf3237f026b21e2649d3ccd373984f06ad7b75e60008b7066`; with the eight listed (final replay) `3a1f69fbec81ca1460950997ddc91d4800d1cf9b35e25e8f555cd4024b7e7bdd` |
| HEC-RAS 7.0.2 example archive used by the chain | Inputs of that section | `5f6da1e2b718cb86cca35a18bc7ddd9f77be775ad6f706d4456fdf9db22411d0` |
| fast-mesh 0.1.1 mesh for Bald Eagle g11 (HDF) and its receipt (Markdown) | The refused fast-mesh case | mesh `c6d7ce8ebb450781cda06cc031d7bea3d6398ed15253a89bc4c3b0c1f3cd7a5f`; receipt `7438b629265daf40bde4e2e1635935e623836ff20b50de317ded958b0d2de84d` |


## Adding a row

Add a row only with a retained comparison receipt: record its SHA-256, the HEC-RAS version and the
reference core count in the same change, and cite the receipt in [validation.md](validation.md). Write
`unmeasured` when no receipt exists and `unrecorded` when a core count is not stated. See also
[known-gaps.md](known-gaps.md).

