# Fast-Precompute Documentation

<p align="center"><img src="images/logo/ras-commander-fast-precompute_logo.svg" alt="RAS Commander Fast-Precompute: Experimental Rust Plan Pre-Compute Engine (Opt-In)" width="450"></p>

!!! warning "Experimental · Opt-In Only · Not for Regulatory Use"
    `ras-commander-fast-precompute` (`fast-precompute`) is an **experimental, opt-in** Rust
    reproduction of HEC-RAS Stage 2 ("Completing Geometry, Flow and Plan"). Native HEC-RAS
    remains the default in
    [RAS Commander](https://rascommander.info/ras/native-engine/#precompute-engine). This engine
    is independent of HEC/USACE and is **not for regulatory use** (floodplain studies, permits,
    and regulatory submittals must use official HEC-RAS). Unqualified plans or modified inputs
    are refused fail-closed (exit code 3). Compare every bundle and downstream solve against
    native HEC-RAS — including `RasValidate.compare_engines()` grading **L1**, **L2**, **L3**,
    or **other** — so engineers can decide whether outputs fit their **research and
    non-regulatory** work.

Developer and qualification documentation for `ras-commander-fast-precompute` (**Stage 2** of the
experimental Rust compute pipeline): for a fingerprinted qualified unsteady plan, it writes the
pre-solve handoff bundle that HEC-RAS hands to its unsteady solver — `.pNN.tmp.hdf`, `.bNN`, and
`.xGG` — atomically without modifying inputs.

For how Stage 2 fits into the full RAS Commander pipeline alongside `fast-preprocess` and
`fast-unsteady`, see [Native Rust Engines](https://rascommander.info/ras/native-engine/#precompute-engine)
and [Native Engine Compatibility](https://rascommander.info/ras/engine-compatibility/).

## Guides and Qualification Records

| Page | Covers |
|---|---|
| [Usage](usage.md) | CLI commands (`capabilities`, `build`), options (`--cores`, `--frozen-geometry-ledger`), receipt JSON schemas, and exit codes. |
| [Equivalence Record](equivalence.md) | Per-model equivalence tiers, retained receipt SHA-256 hashes, Windows vs. Linux replay notes, and `fast-preprocess 0.2.0` handoff evidence. |
| [Stock 7.0.2 Plans (92-Plan Record)](stock-702-plans.md) | Per-plan qualification results across all 92 registered unsteady plans in the official HEC-RAS 7.0.2 example archive. |
| [Validation Record](validation.md) | Comparison criteria, volatile-attribute allowlists, how rules were established, and partial/unqualified cases. |
| [Known Gaps](known-gaps.md) | Refusal classes, single-capture assumptions, and current scope limits. |
| [Releasing](releasing.md) | Draft-and-verify release workflow, glibc 2.28 floor checks, and artifact verification. |

## Related Experimental Pipeline Engines

- **Stage 1 — Geometry Preprocessor:** [Fast-Preprocess Docs](https://rascommander.info/fastpreprocess/) (`ras-commander-fast-preprocess`)
- **Stage 3 — Unsteady Solver & L1/L2 Harness:** [Fast-Unsteady Docs](https://rascommander.info/fastunsteady/) (`ras-commander-fast-unsteady`)
- **RAS Commander Native Rust Engines Overview:** [rascommander.info/ras/native-engine/](https://rascommander.info/ras/native-engine/)
