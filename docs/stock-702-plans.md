# HEC-RAS 7.0.2 stock unsteady plans: per-plan record

This table lists each of the 92 registered unsteady plans in the official HEC-RAS 7.0.2 example
archive ([HEC release 1.0.48](https://github.com/HydrologicEngineeringCenter/hec-downloads/releases/tag/1.0.48)).
Each row compares the Rust bundle (`.pNN.tmp.hdf` typed objects, `.bNN`, `.xGG`) with a strict
native HEC-RAS 7.0.2 pre-solve handoff that used the same qualified geometry cache. "Bitwise" means
every typed dataset, included attribute, encoding and storage layout matched, and both sidecars were
byte-identical, with only the default metadata exceptions in [validation.md](validation.md#equivalence-criteria).

**Result count.** 90 of the 92 plans pass. The two that are not equivalent are BaldEagleCrkMulti2D p03 and
p06 on the 8-core archived reference: the engine refuses both with `input.fingerprint` because the stock g09
geometry cache in the example archive is not the qualified one, so no 8-core comparison is claimed for them.

**Core-count scope.** These references are the archived stock handoffs. A later audit found that
none of the 92 was captured at one core: all record 8 for the HDF 1D Cores setting (audit `6c3345cd…`, [evidence index](equivalence.md#evidence-index)). The one-core
release gate is recorded separately in [validation.md](validation.md#one-core-release-gate).

The rows are transcribed from the stock qualification ledger (SHA-256 `58fce9b6…`, [evidence index](equivalence.md#evidence-index)).
The two scoped-exception rows (Chippewa_2D p02, DavisStormSystem p02) are recorded as
`equivalent-under-allowlist` there.

| Plan | Source folder | Compared | Result |
| --- | --- | --- | --- |
| SedRuleLat p05 | 1D Sediment Transport/Unsteady Sediment with Concentration Rules | 138 datasets, `.b05`, `.x03` | Bitwise |
| Baxter p02 | 1D Steady Flow Hydraulics/Baxter RAS Mapper/RAS Model | 134 datasets, `.b02`, `.x02` | Bitwise |
| BaldEagle p01 | 1D Unsteady Flow Hydraulics/Balde Eagle Creek | 128 datasets, `.b01`, `.x01` | Bitwise |
| beaver p03 | 1D Unsteady Flow Hydraulics/Bridge Hydraulics | 107 datasets, `.b03`, `.x01` | Bitwise |
| ContExp p01 | 1D Unsteady Flow Hydraulics/ContractionExpansionMinorLosses | 103 datasets, `.b01`, `.x01` | Bitwise |
| ContExp p03 | 1D Unsteady Flow Hydraulics/ContractionExpansionMinorLosses | 103 datasets, `.b03`, `.x02` | Bitwise |
| ContExp p04 | 1D Unsteady Flow Hydraulics/ContractionExpansionMinorLosses | 103 datasets, `.b04`, `.x03` | Bitwise |
| Beav_Culvert p01 | 1D Unsteady Flow Hydraulics/Culvert Hydraulics | 106 datasets, `.b01`, `.x01` | Bitwise |
| CulvertFlap p01 | 1D Unsteady Flow Hydraulics/Culverts with Flap Gates | 110 datasets, `.b01`, `.x01` | Bitwise |
| BaldEagleDamBrk (1D) p02 | 1D Unsteady Flow Hydraulics/Dam Breaching | 140 datasets, `.b02`, `.x02` | Bitwise |
| BaldEagleDamBrk (1D) p03 | 1D Unsteady Flow Hydraulics/Dam Breaching | 140 datasets, `.b03`, `.x02` | Bitwise |
| BaldEagleDamBrk (1D) p04 | 1D Unsteady Flow Hydraulics/Dam Breaching | 137 datasets, `.b04`, `.x01` | Bitwise |
| BaldEagleDamBrk (1D) p05 | 1D Unsteady Flow Hydraulics/Dam Breaching | 142 datasets, `.b05`, `.x01` | Bitwise |
| BaldEagleDamBrk (1D) p06 | 1D Unsteady Flow Hydraulics/Dam Breaching | 140 datasets, `.b06`, `.x02` | Bitwise |
| BaldEagleDamBrk (1D) p07 | 1D Unsteady Flow Hydraulics/Dam Breaching | 140 datasets, `.b07`, `.x02` | Bitwise |
| BaldEagleDamBrk (1D) p08 | 1D Unsteady Flow Hydraulics/Dam Breaching | 136 datasets, `.b08`, `.x03` | Bitwise |
| BaldEagleDamBrk (1D) p09 | 1D Unsteady Flow Hydraulics/Dam Breaching | 140 datasets, `.b09`, `.x02` | Bitwise |
| BaldEagleDamBrk (1D) p10 | 1D Unsteady Flow Hydraulics/Dam Breaching | 140 datasets, `.b10`, `.x02` | Bitwise |
| BaldEagleDamBrk (1D) p11 | 1D Unsteady Flow Hydraulics/Dam Breaching | 145 datasets, `.b11`, `.x01` | Bitwise |
| ElevControledGates p01 | 1D Unsteady Flow Hydraulics/Elevation Controled Gates | 103 datasets, `.b01`, `.x01` | Bitwise |
| Inline_3Gates p01 | 1D Unsteady Flow Hydraulics/Inline Structure with Gated Spillways | 103 datasets, `.b01`, `.x01` | Bitwise |
| IBStageFlowTest p01 | 1D Unsteady Flow Hydraulics/Internal Stage and Flow Boundary Condition | 103 datasets, `.b01`, `.x01` | Bitwise |
| JunctionHydraulics p01 | 1D Unsteady Flow Hydraulics/JunctionHydraulics | 117 datasets, `.b01`, `.x01` | Bitwise |
| JunctionHydraulics p02 | 1D Unsteady Flow Hydraulics/JunctionHydraulics | 117 datasets, `.b02`, `.x02` | Bitwise |
| JunctionHydraulics p03 | 1D Unsteady Flow Hydraulics/JunctionHydraulics | 85 datasets, `.b03`, `.x04` | Bitwise. The native capture used a disposable single-plan roster with the retired energy-bridge option disabled. |
| JunctionHydraulics p04 | 1D Unsteady Flow Hydraulics/JunctionHydraulics | 85 datasets, `.b04`, `.x03` | Bitwise |
| TwoGateGrps p01 | 1D Unsteady Flow Hydraulics/Lateral Strcuture with Gates | 108 datasets, `.b01`, `.x01` | Bitwise |
| LatMultXS p01 | 1D Unsteady Flow Hydraulics/Lateral Structure Overflow Weir | 106 datasets, `.b01`, `.x01` | Bitwise |
| 3Reach_with_Lat p01 | 1D Unsteady Flow Hydraulics/Lateral Structure connected to a River Reach | 118 datasets, `.b01`, `.x01` | Bitwise |
| Beav_Lateral p01 | 1D Unsteady Flow Hydraulics/Lateral Structure with Culverts and Gates | 110 datasets, `.b01`, `.x01` | Bitwise |
| LatWeirCulverts p01 | 1D Unsteady Flow Hydraulics/Lateral Structure with Culverts | 108 datasets, `.b01`, `.x01` | Bitwise |
| LeveeBreach p01 | 1D Unsteady Flow Hydraulics/Levee Breaching | 111 datasets, `.b01`, `.x01` | Bitwise |
| MixedFlow p02 | 1D Unsteady Flow Hydraulics/Mixed Flow Regime | 80 datasets, `.b02`, `.x01` | Bitwise |
| 3ReachUnsteady p01 | 1D Unsteady Flow Hydraulics/Multiple Reaches with Hydraulic Structures | 117 datasets, `.b01`, `.x01` | Bitwise |
| 3ReachUnsteady p02 | 1D Unsteady Flow Hydraulics/Multiple Reaches with Hydraulic Structures | 87 datasets, `.b02`, `.x02` | Bitwise |
| ROCK_TEST p02 | 1D Unsteady Flow Hydraulics/NavigationDam | 103 datasets, `.b02`, `.x02` | Bitwise |
| StPaul p03 | 1D Unsteady Flow Hydraulics/NavigationDam | 105 datasets, `.b03`, `.x02` | Bitwise |
| PumpRule p03 | 1D Unsteady Flow Hydraulics/Pumping Station with Rules | 108 datasets, `.b03`, `.x01` | Bitwise |
| Pumps p01 (Pumping Station with Rules) | 1D Unsteady Flow Hydraulics/Pumping Station with Rules | 119 datasets, `.b01`, `.x01` | Bitwise |
| Pumps p01 (Pumping Station) | 1D Unsteady Flow Hydraulics/Pumping Station | 119 datasets, `.b01`, `.x01` | Bitwise |
| Canal p01 | 1D Unsteady Flow Hydraulics/Rule Operations | 115 datasets, `.b01`, `.x01` | Bitwise |
| RuleAndTimeSeries p01 | 1D Unsteady Flow Hydraulics/Rule Operations | 119 datasets, `.b01`, `.x01` | Bitwise |
| RulePoolAndLat p01 | 1D Unsteady Flow Hydraulics/Rule Operations | 104 datasets, `.b01`, `.x01` | Bitwise |
| RuleTimeofDay p01 | 1D Unsteady Flow Hydraulics/Rule Operations | 103 datasets, `.b01`, `.x01` | Bitwise |
| BaldEDmbrk p01 | 1D Unsteady Flow Hydraulics/Simplified Physical Breaching | 132 datasets, `.b01`, `.x02` | Bitwise |
| L40_Levee_Outflow_H p06 | 1D Unsteady Flow Hydraulics/Simplified Physical Breaching | 117 datasets, `.b06`, `.x02` | Bitwise |
| LeveeBreachErosion p01 | 1D Unsteady Flow Hydraulics/Simplified Physical Breaching | 111 datasets, `.b01`, `.x01` | Bitwise |
| Beaver_LS_SAConn p01 | 1D Unsteady Flow Hydraulics/Storage Area Hydraulic Connection | 120 datasets, `.b01`, `.x01` | Bitwise |
| Ungaged_area p02 | 1D Unsteady Flow Hydraulics/UngagedAreaInflows | 100 datasets, `.b02`, `.x02` | Bitwise |
| Ungaged_area p03 | 1D Unsteady Flow Hydraulics/UngagedAreaInflows | 80 datasets, `.b03`, `.x02` | Bitwise |
| UnsteadyEncroachment p02 | 1D Unsteady Flow Hydraulics/Unsteady Flow Encroachment Analysis | 106 datasets, `.b02`, `.x01` | Bitwise |
| UnsteadyEncroachment p03 | 1D Unsteady Flow Hydraulics/Unsteady Flow Encroachment Analysis | 109 datasets, `.b03`, `.x01` | Bitwise. Uses a separately captured plan-conditioned geometry image and the prior p02 result. Cold generation of the encroached tables is open. |
| Chippewa_2D p02 | 2D Sediment Transport/Chippewa_2D | 121 datasets, `.b02`, `.x01` | Bitwise, with two scoped geometry timestamp exceptions on Perimeter 1 ([criteria](validation.md#equivalence-criteria)). |
| Weise p01 | 2D Sediment Transport/Weise_2D | 118 datasets, `.b01`, `.x08` | Bitwise |
| BaldEagleCrkMulti2D p01 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 145 datasets, `.b01`, `.x01` | Bitwise. The native 7.0.2 capture needed a seeded, previously qualified g01 cache, because the cold stock cache timed out. |
| BaldEagleCrkMulti2D p02 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 145 datasets, `.b02`, `.x01` | Bitwise. The native capture was seeded from the qualified p01 cache. |
| BaldEagleCrkMulti2D p03 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 132 datasets, `.b03`, `.x09` | Not claimed on the archived 8-core route: the stock row is refused (`input.fingerprint`). The one-core result is in [validation.md](validation.md#one-core-release-gate). An independent fresh native refresh differs in land-cover Internal Cells row order (259 rows) and two timestamps. |
| BaldEagleCrkMulti2D p04 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 145 datasets, `.b04`, `.x13` | Bitwise |
| BaldEagleCrkMulti2D p05 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 160 datasets, `.b05`, `.x03` | Bitwise |
| BaldEagleCrkMulti2D p06 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 141 datasets, `.b06`, `.x09` | Not claimed on the archived 8-core route: the stock row is refused (`input.fingerprint`). The one-core replay is bitwise on Windows; on Linux it differs in two precipitation weight datasets at rounding level ([validation.md](validation.md#one-core-release-gate)). 296 rows differ in order on an independent refresh. The DSS6 input matched by SHA-256. |
| BaldEagleCrkMulti2D p13 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 231 datasets, `.b13`, `.x06` | Bitwise |
| BaldEagleCrkMulti2D p15 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 172 datasets, `.b15`, `.x08` | Bitwise |
| BaldEagleCrkMulti2D p17 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 173 datasets, `.b17`, `.x10` | Bitwise |
| BaldEagleCrkMulti2D p18 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 157 datasets, `.b18`, `.x11` | Bitwise |
| BaldEagleCrkMulti2D p19 | 2D Unsteady Flow Hydraulics/BaldEagleCrkMulti2D | 134 datasets, `.b19`, `.x12` | Bitwise |
| Muncie p01 | 2D Unsteady Flow Hydraulics/Muncie | 116 datasets, `.b01`, `.x01` | Bitwise |
| Muncie p03 | 2D Unsteady Flow Hydraulics/Muncie | 145 datasets, `.b03`, `.x02` | Bitwise |
| Muncie p04 | 2D Unsteady Flow Hydraulics/Muncie | 152 datasets, `.b04`, `.x04` | Bitwise |
| Diamond p01 | Applications Guide/Example 17 - Unsteady Flow Application | 135 datasets, `.b01`, `.x01` | Bitwise |
| InlineStructureE p01 | Applications Guide/Example 18 - Advanced Inline Structure | 121 datasets, `.b01`, `.x01` | Bitwise |
| ModPulsRoutingTes p03 | Applications Guide/Example 19 - Hydrologic Routing - ModPuls | 82 datasets, `.b03`, `.x02` | Bitwise |
| ModPulsRoutingTes p06 | Applications Guide/Example 19 - Hydrologic Routing - ModPuls | 82 datasets, `.b06`, `.x03` | Bitwise |
| HagerLatWeir p06 | Applications Guide/Example 20 - HagerLatWeir | 97 datasets, `.b06`, `.x02` | Bitwise |
| HagerLatWeir p07 | Applications Guide/Example 20 - HagerLatWeir | 97 datasets, `.b07`, `.x04` | Bitwise |
| HagerLatWeir p08 | Applications Guide/Example 20 - HagerLatWeir | 97 datasets, `.b08`, `.x05` | Bitwise |
| Overflow p01 | Applications Guide/Example 21 - Overflow Gates | 101 datasets, `.b01`, `.x01` | Bitwise |
| Overflow p02 | Applications Guide/Example 21 - Overflow Gates | 101 datasets, `.b02`, `.x02` | Bitwise |
| Overflow p03 | Applications Guide/Example 21 - Overflow Gates | 101 datasets, `.b03`, `.x01` | Bitwise |
| Overflow p04 | Applications Guide/Example 21 - Overflow Gates | 101 datasets, `.b04`, `.x01` | Bitwise |
| Overflow p05 | Applications Guide/Example 21 - Overflow Gates | 120 datasets, `.b05`, `.x03` | Bitwise |
| Overflow p06 | Applications Guide/Example 21 - Overflow Gates | 101 datasets, `.b06`, `.x04` | Bitwise |
| Overflow p07 | Applications Guide/Example 21 - Overflow Gates | 101 datasets, `.b07`, `.x05` | Bitwise |
| BeaverSALeak p01 | Applications Guide/Example 22 - Groundwater Interflow | 116 datasets, `.b01`, `.x01` | Bitwise |
| GroundwaterInterac p01 | Applications Guide/Example 22 - Groundwater Interflow | 120 datasets, `.b01`, `.x01` | Bitwise |
| GroundwaterInterac p02 | Applications Guide/Example 22 - Groundwater Interflow | 119 datasets, `.b02`, `.x02` | Bitwise |
| OrleansEx p02 | Applications Guide/Example 23 - Urban Modeling | 139 datasets, `.b02`, `.x04` | Bitwise |
| Manning'snCalibra p01 | Applications Guide/Example 24 - Mannings-n-Calibration | 173 datasets, `.b01`, `.x01` | Bitwise |
| Manning'snCalibra p02 | Applications Guide/Example 24 - Mannings-n-Calibration | 173 datasets, `.b02`, `.x01` | Bitwise |
| Manning'snCalibra p03 | Applications Guide/Example 24 - Mannings-n-Calibration | 173 datasets, `.b03`, `.x01` | Bitwise |
| Manning'snCalibra p04 | Applications Guide/Example 24 - Mannings-n-Calibration | 173 datasets, `.b04`, `.x01` | Bitwise |
| Manning'snCalibra p05 | Applications Guide/Example 24 - Mannings-n-Calibration | 173 datasets, `.b05`, `.x01` | Bitwise |
| DavisStormSystem p02 | Pipes/Davis | 191 datasets, `.b02`, `.x02` | Equivalent except eight listed cache attributes ([equivalence.md](equivalence.md#davisstormsystem-p02)). |
