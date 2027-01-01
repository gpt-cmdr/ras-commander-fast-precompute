# Validation

This page records what has been compared and what the comparisons found. A result applies only to the
exact project, plan, HEC-RAS version, input revisions and geometry cache it names. It does not
extend to other inputs. Each result cites the SHA-256 of the retained file it rests on; the hashes are
listed in the [evidence index](equivalence.md#evidence-index) or the [6.6 receipts](#retained-66-comparison-receipts). The files are held by the maintainers and are not published (see
[known-gaps.md](known-gaps.md#evidence-is-not-yet-public)). A claim without a listed hash is marked
`unmeasured`.

No benchmark timings are recorded here.

For each model and plan, its tier, reference core count, refusal keys and the SHA-256 of its retained
receipt, see [equivalence.md](equivalence.md).

## General 2D route

`--general-2d` ([usage](usage.md#general-2d-route)) admits plans by feature, so these comparisons show that its
rules reproduce the six native bundles below. They do not qualify any other model. All six captures are of
one 2D diffusion-wave model, on an 8-processor Windows host with automatic core cards, made through RAS Commander.
Each Rust bundle was built from the captured text and geometry with `--host-processors 8`. The
[bundle harness](https://github.com/gpt-cmdr/ras-commander-fast-precompute/blob/main/harness/compare_bundle.py) compared it under the default allowlist.

| HEC-RAS | Case | Result | Receipt SHA-256 |
|---|---|---|---|
| 7.0.2 | Two inflows, normal-depth outlet | equivalent | `7ebde80eda2e4a4c7f84cf2198d42d24c2c642056844bc129549512c0e1d7bc7` |
| 7.0.2 | Constant stage outlet | equivalent | `fc4048f7380971ea3cdd023f47ad187cbf64508d6bec72b6516dc65c3dcb05be` |
| 7.0.2 | Inflow on an internal boundary line | equivalent | `aa7ad26c502a7f705b4485a181f9870b5b1fd8cfbb4418e03f1e8c21d2d5d07f` |
| 6.6 | Two inflows, normal-depth outlet | equivalent | `4db6e2123eb86cf76b77a3f59de0580a1cba7e192478ae32468d8fcc099133c1` |
| 6.6 | Constant stage outlet | equivalent | `ad016264e3788b148c7f2582a0bc5717af2f58e965b4edb84e4e9e2d72c1fa77` |
| 6.6 | Constant stage outlet, `Use Initial Stage=-1` | equivalent | `9b689ceea4830ff5608062aea02ffaac5025b165b7faa6f16b121baa4fc74406` |

"Equivalent" means every HDF object, type, shape, value and attribute outside the three default exceptions
matched, and both sidecars were byte-identical.

Rules found in these captures:

- **Stage outlet.** A `Stage Hydrographs` dataset takes the place of `Normal Depths`, with the same faces, face
  points and face fractions. `Use Initial Stage` is `True` when the card is absent.
- **7.0.2 differences from 6.6.** `Normal Depths` has no `BC Line WS` attribute, `Plan Parameters` holds
  `Reproducibility Mode = 0`, automatic core cards become the host's count, the boundary sidecar names the
  DSS file relative to the project, and the execution sidecar has 49 lines instead of 59.
- **Hydrograph count.** The count in the boundary sidecar includes flow and stage lines, not normal-depth lines.
- **Unmeasured.** `Use Initial Stage=0` writes `False` in 6.6. This rests on a recorded observation of a 6.6 run,
  not on a capture compared here.

Two input variants were captured in 7.0.2 and in 6.6, with one processor per run. They have no retained receipt:

- **`Run PostProcess=-1` against `0`.** The two native runs of each release differ only in dates and times and in
  the paths that name the capture folder. In 7.0.2 both sidecars are byte-identical. In 6.6 the execution sidecar
  is, and the boundary sidecar differs in its absolute DSS path. Neither release writes the switch to the plan HDF.
- **Geometry text as 6.3.1 saves it** against the same text as 7.0.2 saves it: coordinate rows padded to 48
  characters, `2D Multiple Face Mann n=0`, and no `2D Face Min Length Ratio=`. Compiled from text alone, the two
  geometries and pre-solve files hold the same values, with a ratio of `0.05` and the switch off. The two differ only
  in dates and paths.

In both releases the bundle built here from the `-1` plan matched its native files under the same exceptions. The
6.3.1 text was also built here, with a geometry that has a land cover layer, and matched the native bundle of the
7.0.2 text apart from the folder path. The text-only geometries have no layer, and this route
[refuses them](known-gaps.md#general-2d-route).

**Internal boundary lines.** 289 invented lines were added to the same mesh and compiled by HEC-RAS 7.0.2. Of
these, 220 are random. Another 53 were chosen because two or more crossed cells lie past the face point nearest to one
end, with 16 lines for comparison. HEC-RAS 6.6 compiled the 220 random lines to the same cells and faces. These runs have no retained receipt:

- The chain stops at a face point, and the line may go on through one to three cells around it. All of them have that
  point as a corner, and none needs a face of the chain.
- The chain stops at the face point nearest to the end of the line, except at 5 of the 289 ends. There it stops earlier,
  at the first point that is level with the end of the line. No chain starts that way.
- The route accepts 281 of the 289 lines. The other eight are described in
  [known gaps](known-gaps.md#general-2d-route).
- Two more 7.0.2 bundles were captured with only the accepted lines, 68 and 213 of them. The bundles built here are
  equivalent under the same rules, with byte-identical sidecars.

Two further checks have no retained receipt and are `unmeasured`: a geometry built from text only with
fast-mesh 0.2.0 and fast-preprocess 0.3.0 gave the same sidecars, plan data and event conditions as the
native capture, apart from the project path; and fast-unsteady 0.7.0 opened and completed a
one-hour version of each case except the 6.6 normal-depth one, and of that text-only build.

The stricter relations in the [usage page](usage.md#general-2d-route) hold in all six captured geometries
and in the text-only build. The anonymous model has 8,123 cells and 17,880 faces in five of the captures; the
internal-line case has its own mesh.

The unit tests in `general_2d/tests.rs` use an invented mesh. They break one relation at a time and check that
the refusal names it.

## General 1D route

`--general-1d` ([usage](usage.md#general-1d-route)) admits plans by feature. Its rules were compared with the native
files of the unsteady plans in the HEC-RAS 6.6 example projects. Each plan was run once through RAS Commander on Windows with one
core, and its `.pNN.tmp.hdf`, `.bNN` and `.xGG` were kept before the solver changed them. The Rust bundles were built from
the same text and the same compiled geometry. The
[bundle harness](https://github.com/gpt-cmdr/ras-commander-fast-precompute/blob/main/harness/compare_bundle.py) compared them under the default allowlist.

| Project file and plan | Covers | Result | Receipt SHA-256 |
|---|---|---|---|
| BaldEagle p01 | Bridge, inline structure with gates | `.x01` differs in one line; the rest is equivalent | `3fc7d40d0c779c3de1704331e9b48facf2bc12637dd277ad7c5a6984593eadfa` |
| beaver p03 | Bridge with piers | equivalent | `1f59b797d5fa8ded10a99286f2ff22036f726362a79d3bd780aaeef4cd9212da` |
| ContExp p01 | Inline structure with gates | equivalent | `cba2bf42ba2342d6bc9096a04a3c8446e16e7083750189339bb5410466b452cf` |
| ContExp p03 | Inline structure with gates | equivalent | `5aed1bc54e91338e3738e108c1e9f12f6793bee90472cc605ba504e02758bd87` |
| ContExp p04 | Inline structure with gates, minor losses | equivalent | `12d27f44ca6a3fa668b1e4cae40a7b254e9f9dc34e8a487f67716cc7f7b90082` |
| Beav_Culvert p01 | Culverts | equivalent | `e43ba6d7b4efdd0bdf31ace76d09cb9dfd12517d95d726e89a9e7b1b2e2f0e87` |
| CulvertFlap p01 | Lateral structure with flap-gated culverts, storage area | equivalent | `398bf3d56e5e4259d4f0d6c0a68afc5b1f29ec094e9fa1ac7a8e21bd01794e62` |
| Diamond p01 | Four junctions, multiple openings, lateral structures, storage areas and connections | equivalent | `ed2dc363096c1bfbdd456ba4868271f79c3da989572d71958f4819c917845143` |
| ModPulsRoutingTes p06 | Unsteady routing without structures | equivalent | `4783b2f4f5531c6e408d508d8fedf65338a9c28347f0ee1ca536e50e11b96d5f` |
| Inline_3Gates p01 | Ogee inline weir with radial gates | equivalent | `1ae4eefe28efe350116e0fd1f5dd2902ccd251aa950838c2bd2cb067b15eabf4` |
| JunctionHydraulics p01 | Junction, bridge, culverts | equivalent | `31a75cde7d9b08755ada51d929cc73c82997362f69a96ca95c86ff10b8217671` |
| JunctionHydraulics p02 | Junction, bridge, culverts | equivalent | `2e99ab89df2d7748380ed70b53183f6d745ac9ca11c934870e60a89770a1afeb` |
| TwoGateGrps p01 | Lateral structure with two gate groups, storage area | equivalent | `11bbfb05f51439e0f2b8e3d9c0daeccd20d1e8133bb7c9d4154b6165b8f6a9ef` |
| Beav_Lateral p01 | Lateral structure with a gate and culverts, storage area | equivalent | `6ef0d40998ea14d39d23107d038ee485fd1819c3f947d0052fceb63d903ffd06` |
| LatMultXS p01 | Lateral weir along several sections, storage area | equivalent | `c6e1fad16e1a2278e3e026e8cf435f3e65f6d8cf9d400a166a616abad2b3aba9` |
| LatWeirCulverts p01 | Lateral weir with culverts, storage area | equivalent | `79cf96ba7d2cde53aa856cd6f2e5c0657560c4fbc08fceff480dac9569fb232a` |
| MixedFlow p02 | Mixed flow regime, stage hydrograph | equivalent | `1b8c1193fceb7041f1d6d93693426bcd663f07e2da3f306806a9d3697a4981e9` |
| 3ReachUnsteady p01 | Junction, bridge, culverts | equivalent | `5dae6aa90a71ec295af2f73e749b8bd24817b205a680675e7c062ad3f1853854` |
| Beaver_LS_SAConn p01 | Lateral structures, storage area connection with culverts | equivalent | `3ce9af3d01c44b6cb18ba7abd59982536180a39391c0091c31f49d050166576c` |

"Equivalent" has the same meaning as for the 2D route: all of the plan HDF outside the three default exceptions, and both
sidecars byte for byte. In `BaldEagle p01` the plan HDF and `.b01` are equivalent. `.x01` has one line of 8,179 with
another last digit in an elevation: 744.8254 in the native file, 744.8255 here.

Results do not extend to other models, core counts or releases. The other captured plans of the example projects were refused
with exit code 3, because they use a 2D area or something else that [usage](usage.md#general-1d-route) lists as refused.

**Solver acceptance.** The native and the Rust bundle of each plan were solved with fast-unsteady 0.7.0 on one thread, without
`--x-from-sibling-plan`. The retained log has the SHA-256
`bd8f01f5e9568e7f34e68280860b37d682485b2d219e2062a890c0379abf8a8e`:

- 18 plans were accepted and solved with both bundles. All `Results` datasets are bit-identical except the two copies of the
  compute messages. The largest difference in water surface and in flow is 0.
- `Beav_Lateral p01` is refused alike with both bundles (`geometry.lateral_gate_and_culvert`), because the solver has not
  qualified a lateral structure with gates and culverts.
- A bundle with a short identifier other than the one in the plan HDF is rejected by the solver as invalid. The same
  bundle built with `--short-id-from-hdf` is accepted. This check has no retained receipt and is `unmeasured`.

This shows that the solver reads the same model from both. It says nothing about how close the solver is to HEC-RAS.

Rules found in these captures:

- **Source of the numbers.** The execution sidecar repeats the binary32 values of the compiled geometry, in columns of
  eight. A value that does not fit loses its last digits: native cuts a negative value, or one with a negative exponent, and
  rounds the others.
- **Bridge outlines.** The sidecar holds the open part of each bridge section, with the deck, piers and abutments cut
  out. HEC-RAS computes the crossing points, and so does this route. This is where the last digit can differ.
- **File names.** The plan HDF names the geometry and flow files after the project file.
- **Flap gates** on lateral culverts do not change the execution sidecar.

## HEC-RAS 6.6 Legacy Model Support

These one-core profiles refer to the tested revisions in
[legacy66_inputs.json](../crates/ras-commander-fast-precompute/src/legacy66_inputs.json).
The HDF banner is `HEC-RAS 6.6 September 2024`. Older project text may still describe
the release that authored a model. The actual geometry HDF and all required inputs
are checked before publishing. For each native reference the pre-solve files came
from RAS Commander. The Rust build used the corresponding Windows project path in
the serialized output. The [bundle harness](../harness/compare_bundle.py) checks the
temporary plan HDF, both sidecars and additional files under its existing rules.

### Matching geometry input

The two producers used the same compiled geometry. The fresh p18 mesh uses a second native fingerprint, distinct from the archived g11 geometry in the cold solver run. A fresh MIDG02 capture changed eight face perimeter values, and the UPGU3 repeat changed two curve rows for one face. The alternate native outputs are pinned independently. This isolates plan and sidecar generation. Chippewa uses the compiled geometry in its retained pre-solve file for this comparison only.

| One-core plan | Exact datasets | Byte-exact sidecars | Schema differences | Attribute differences outside exceptions | Strict |
|---|---:|---:|---:|---:|---|
| Bald Eagle p06 | 130/130 | 2/2 | 0 | 0 | pass |
| Bald Eagle p18 | 143/143 | 2/2 | 0 | 0 | pass |
| Bald Eagle p19 | 123/123 | 2/2 | 0 | 0 | pass |
| Chippewa p02 | 90/90 | 2/2 | 0 | 0 | pass |
| WA3 p01 | 109/109 | 2/2 | 0 | 0 | pass |
| Second Amite project p01 | 124/124 | 2/2 | 0 | 0 | pass |
| MIDG02 p01 | 158/160 | 2/2 | 0 | 0 | fail |
| UPGU3 p01 | 125/127 | 2/2 | 0 | 0 | fail |

### Cold geometry versus independent native geometry

These comparisons use newly written geometry on the Rust side and an independently prepared native geometry on the reference side. Source dates, processing dates and the producer marker carry through into the plan. Chippewa also uses equivalent projection text and relocated material paths. These differences remain visible to the gate. The independent p18 capture changed mesh numbering, including 163 cell center rows in BaldEagleCr and the execution-sidecar indexes. The strict comparison includes this difference. The controlled g11 replay below tests the original numbering.

| One-core plan | Exact datasets | Byte-exact sidecars | Schema differences | Attribute differences outside exceptions | Strict |
|---|---:|---:|---:|---:|---|
| Bald Eagle p06 | 130/130 | 2/2 | 0 | 17 | fail |
| Bald Eagle p18 | 122/143 | 1/2 | 1 | 6 | fail |
| Bald Eagle p19 | 123/123 | 2/2 | 0 | 5 | fail |
| Chippewa p02 | 90/90 | 2/2 | 0 | 17 | fail |

### Cold p18 against the original native numbering

| One-core plan | Exact datasets | Byte-exact sidecars | Schema differences | Attribute differences outside exceptions | Strict |
|---|---:|---:|---:|---:|---|
| Bald Eagle p18 | 143/143 | 2/2 | 0 | 4 | fail |

### Same compiled g11 on both sides

| One-core plan | Exact datasets | Byte-exact sidecars | Schema differences | Attribute differences outside exceptions | Strict |
|---|---:|---:|---:|---:|---|
| Bald Eagle p18 | 143/143 | 2/2 | 0 | 0 | pass |

### Cold geometry supplied to both producers

The native run started with the Rust geometry as the only compiled geometry in the project. Native preparation rewrote each file. All 462 geometry datasets and the fast-preprocess producer marker were retained in the native temporary plans. Rust used the same original geometry file in each comparison.

| One-core plan | Exact datasets | Byte-exact sidecars | Schema differences | Attribute differences outside exceptions | Strict |
|---|---:|---:|---:|---:|---|
| Bald Eagle p06 | 130/130 | 2/2 | 16 | 8 | fail |
| Bald Eagle p18 | 143/143 | 2/2 | 10 | 0 | pass |
| Bald Eagle p19 | 123/123 | 2/2 | 10 | 0 | pass |
| Chippewa p02 | 90/90 | 2/2 | 4 | 0 | pass |

### Supplemental Windows p06 load on a second host

Apart from the schema differences listed above, the p06 run with the same cold input on both sides differs only on eight layer dates after copying the project. An additional Windows run preserved the source layer bytes and modification times. It showed local clock time in those attributes, a different land-cover hash, one binary64 step in a polygon ordinate and a different negative-station format in three execution-sidecar fields. The timing and formatting results are specific to the tested hosts. This supplemental run is outside the parity gate.

| One-core plan | Exact datasets | Byte-exact sidecars | Schema differences | Attribute differences outside exceptions | Strict |
|---|---:|---:|---:|---:|---|
| Bald Eagle p06 | 129/130 | 1/2 | 16 | 9 | fail |

### Retained 6.6 comparison receipts

The table gives the SHA-256 of each `compare.json` report. Each report identifies the pre-solve reference and checks the external inputs. The sidecar column counts identical `.bNN` and `.xGG` files. Schema differences count missing or extra datasets, structure, type encoding and storage discrepancies.

| Plan | Comparison | Receipt SHA-256 |
|---|---|---|
| Bald Eagle p06 | Same compiled geometry | `37fc0cded9a03d01a0ff29896e2d8dc232f586b2af6bc9f1a90bc89ec4d881b5` |
| Bald Eagle p18 | Same compiled geometry | `80225c6ee6ff2be3145aaade1ef4e0eec2d2a3812cbb562f6676a9ec11d805dd` |
| Bald Eagle p19 | Same compiled geometry | `c1f52ae24fcaa019305130a7ec7603d9a0e68596a65105c804cf48dd2361f274` |
| Chippewa p02 | Same compiled geometry | `0366f6324846d417b2529b98b75bb76f99604be08c4a6fe28c85ca5b834f4338` |
| WA3 p01 | Same compiled geometry | `4f11db75bd62a1a202e62fe4e9793ce4d72a95b06c9a6a8661a12dc7ae12e0f8` |
| Second Amite project p01 | Same compiled geometry | `a4ee87898b814ca188e533ee540c9a4bd0ce69bd3018fa570875704b9fd496c7` |
| MIDG02 p01 | Same compiled geometry | `75e1697d0f5037575f29316dd507594655b6044b751af643a81e63cb43ac56f2` |
| UPGU3 p01 | Same compiled geometry | `fcd0580e2b1e59585f79d804f8a161d5611e95b9291cc25d864f59480fda32cf` |
| Bald Eagle p06 | Independent native geometry | `4569f7496a7ea982d235c89d72b6bbfa2e945be130499ac42b02bf2c3c4a34ab` |
| Bald Eagle p18 | Independent native geometry | `91810b74d008c791b1de29a6a559ea4f16fe001227594d72bdedc5c6071f7b0b` |
| Bald Eagle p19 | Independent native geometry | `9744eea8610bcf5ef31bc7cb3dbc69af19d4e104fcb24f77700d211f408e617a` |
| Chippewa p02 | Independent native geometry | `a4efa9c1b95fbfc158f517283d33f23d181334de22b36fce89c9eef0cc35ef46` |
| Bald Eagle p18 | Cold against original g11 | `be0f0e58879b9c85c9fc6aa2a9e8192e6e217aac2594cafba46114f2d8cae768` |
| Bald Eagle p18 | Same original g11 | `d22ca7ef3c2496ffba4ef2844250fa237c417425113d89fa293fdb617db38868` |
| Bald Eagle p06 | Same cold input | `50f83e6667bc1c53df8cade5575e182f138c67956bf9a479ab345fde2be35a15` |
| Bald Eagle p18 | Same cold input | `06c0b3429df741e4efaa1f3c48ed8559b273ce3c0cf2f157d14b4a3d8a1eab15` |
| Bald Eagle p19 | Same cold input | `1241d1895ac123567a5acf471066b4ecef4b4cdbe58c8a97fbeff3e7e73dbc06` |
| Chippewa p02 | Same cold input | `790854a785bdadd495f401a5757cfa542630a6278b6ababbda0a5065883ca1c1` |
| Bald Eagle p06 | Windows repeat | `37f6c20936aa9d61c857f753dcf0557083476749e15346c7abd8ebb44b76cdaa` |

Bald Eagle used the breach-disabled test revisions. The p06 profile includes gridded
DSS6 precipitation, p18 connects two 2D areas, and p19 combines storage with a 2D
area. Chippewa p02 uses a four-hour hydraulic window with sediment transport disabled.
The four cold builds obtained geometry from fast-preprocess. The independent chain used no pre-existing native plan HDF, sidecars or compiled geometry.
The solver runs used local paths. See
[known limits](known-gaps.md#hec-ras-66-legacy-model-support) for the distinction
between payload equality and a complete bundle comparison.

The CLI rejected labels for 6.3 and 6.4.1, a shortened 6.6 label, changes to plan
and flow text, an unrecognized geometry producer marker, and a single binary64 step in a cell coordinate. All seven probes exited
with code 3 without publishing a directory.

## Equivalence criteria

The gate compares the temporary plan HDF by object path, logical datatype, shape, dataset values and
attributes. It verifies both legacy sidecars (`.bNN` boundary, `.xGG` execution) by SHA-256 and checks
the required external inputs, such as DSS files, by SHA-256. A native reference qualifies only if it
is a strict pre-solve handoff: event conditions are complete, geometry preprocessing is populated,
no `Results` group is present, and no hydraulic advancement was observed. The comparator is `harness/compare_bundle.py`.

Default metadata exceptions (`harness/compare_bundle.py` `DEFAULT_ALLOWLIST`):

| Object | Attribute | Why it varies |
| --- | --- | --- |
| `/Geometry` | `Geometry Time` | Time the geometry was processed |
| `/Event Conditions` | `Date Processed` | Time the event data was processed |
| `/Plan Data/Plan Information` | `Project Filename` | Staged project path |

Scoped exceptions are listed for the case they apply to and are never applied globally. Chippewa_2D
has two timestamps on the Perimeter 1 geometry group. Davis Storm System p02 has eight cache
timestamps across its two flow areas and pipe network.

"Bitwise" on this page means every compared dataset, included attribute, encoding and storage layout
matched, and both sidecars were byte-identical, with only the exceptions above.

### Container-only HDF inputs

External inputs (every file the candidate bundle carries or names in its build receipt, other than
the handoff HDF and the sidecars) are first compared by SHA-256. When the bytes differ and both
copies are HDF5 files (detected with `h5py.is_hdf5`, not by extension), `compare_bundle.py` compares
them again with `harness/hdf_compare.py` `compare_hdf(native, rust, ignored_attributes=())`. The
entry is equivalent, with `"note": "container_only"`, only when that comparison finds no
native-only or Rust-only object, and no link, structure, attribute, payload, type-encoding, storage
or unsupported difference. The same file can differ in bytes because HDF5 writes object addresses,
creation order and free space differently on each write, for example the shipped `<name>.gNN.hdf`
geometry carrier captured twice from the same plan.

Scope and limits:

- External HDF inputs only. The handoff HDF keeps its allowlisted comparison, the `.bNN` and `.xGG`
  sidecars stay byte-exact, and non-HDF files, missing files and files that are not readable as HDF5
  stay byte-exact.
- **No allowlist.** The volatile attributes in the table above do not apply here, so a differing
  `/Geometry` `Geometry Time` in an external HDF is a real difference.
- Each such entry keeps both SHA-256 values and an `hdf` audit summary (`equivalent`,
  `dataset_count`, an empty `ignored_attributes` list and a count per difference class).
- The report lists the entries in a top-level `container_only` array (empty when none), and the
  command prints a note on stderr when the array is not empty, so a run that exits 0 still shows
  that byte equality was not the basis. Cite such a result as dataset-level equality of the named
  files, not as bitwise equality.
- The report schema stays `fast-precompute-parity/v1`: the change only adds a top-level field and
  optional entry fields, and no existing field changes meaning.

## How rules were established

Each rule group below is marked with what, if anything, confirms it.

**2D diffusion-wave eddy viscosity** (`wa2_metadata.rs`; see
[known-gaps.md](known-gaps.md#eddy-viscosity-and-turbulence-in-same-area-diffusion-wave-plans)).
- Confirmed by HEC-RAS comparisons: the values it writes, `2D Turbulence Formulation=None` and the three
  mixing coefficients `0.0`, for plans whose text carries no eddy values (the WA2 comparison `54decaff…`
  at 7.0.1 and the WA3 comparison `46ecd8bb…` at 7.0.2).
- **Assumption:** its 6.x form (`Turbulence Formulation=None` with the three eddy values set). No HEC-RAS
  comparison carries that text.
- **Assumption:** the claim that the solver ignores the plan-text eddy values. No HEC-RAS comparison
  shows it.

**Native HEC-RAS 7.0.2 outputs.** These rules were taken from pre-solve handoffs
captured by stopping a run and from completed runs: the WA3 crest end rule, the WA3 roughness slot
count (71), the host core-count clamp, the structure edit-stamp clamp and the gate user-curve layouts.
The crest end rule (observed on three connections) and the roughness slot count are **assumptions**:
each is a constant taken from one capture until it is derived from native behaviour. The other rules in
this group are described under their own headings in [known-gaps.md](known-gaps.md).

**No recorded origin.** The Bald Eagle p06 precipitation weights are computed by a quadrilateral
coordinate inversion (`grid_weights.rs`). That rule has no recorded origin. It is
**confirmed by a bitwise HEC-RAS comparison on Windows** (the one-core p06 row). On Linux it differs from
native at rounding level in two precipitation weight datasets (see the [one-core release gate](#one-core-release-gate)).

A rule that no retained HEC-RAS comparison confirms is an assumption and is marked as one in
[known-gaps.md](known-gaps.md). Qualification covers only what a retained comparison shows. This page
does not claim that HEC has reviewed, approved or endorsed any rule or result, or given permission for
this work.

## HEC-RAS 7.0.2 stock examples

The official HEC-RAS 7.0.2 example archive registers 153 plans in 77 project files: 92 unsteady,
52 steady and 9 quasi-unsteady.
[HEC release 1.0.48](https://github.com/HydrologicEngineeringCenter/hec-downloads/releases/tag/1.0.48)

**90 of the 92 registered unsteady plans pass** against strict native 7.0.2 handoffs. Each
comparison used the original plan inputs and a qualified geometry cache. The two that are not
equivalent are BaldEagleCrkMulti2D p03 and p06 on the 8-core archived reference: the engine refuses
both with `input.fingerprint`, because the stock g09 geometry cache that ships in the example archive is
not the qualified one, so no 8-core comparison exists for them. Their one-core rows are in the
[one-core release gate](#one-core-release-gate).
[Per-plan record](stock-702-plans.md) · stock qualification ledger `58fce9b6…` ([evidence index](equivalence.md#evidence-index)).
Two plans, Chippewa_2D p02 and DavisStormSystem p02, passed with scoped timestamp exceptions; the other
88 passed with only the three default exceptions.

These limits apply to that result:

- **Geometry caches.** Every comparison reads a qualified, native-refreshed compiled geometry cache
  (`.gNN.hdf`). This engine does not produce geometry caches. The stock archive's own caches are
  refused where they differ, for example the distributed Bald Eagle g09 and the IBStageFlowTest
  and Inline_3Gates caches.
- **Core count.** The archived references were not captured at one core. All 92 record 8 for the
  HDF 1D Cores setting (core-count audit `6c3345cd…`, [evidence index](equivalence.md#evidence-index)). See [one-core release gate](#one-core-release-gate).
- **Capture controls.** Two plans used capture-time controls on a disposable copy: JunctionHydraulics
  p03 and 3ReachUnsteady p02 disabled a retired bridge-conversion option after confirming the geometry
  has only cross sections. Rust compiled the original plan in both cases.
- **UnsteadyEncroachment p03** uses a separately captured plan-conditioned geometry image and the
  prior p02 result as verified inputs. Cold generation of the encroached tables is not covered.
- **Bald Eagle g09 (p03, p06).** The archived 8-core stock rows are refused (no 8-core comparison is
  claimed). On the one-core route the qualified g09 cache is used. An independent fresh native geometry refresh of g09 orders the land-cover `Internal Cells`
  rows differently: 259 rows in p03 and 296 in p06, the same multiset of 694 pairs, plus two
  timestamps. Strict comparison against such a refresh therefore fails.

## One-core release gate

The release gate requires native references captured at one core. A 2026-12-06 audit found 0 of
the 92 archived stock handoffs eligible (`6c3345cd…`). New strict Windows HEC-RAS 7.0.2 one-core captures have been
made for the 11 registered BaldEagleCrkMulti2D stock plans. Replaying the manifest rows on the Linux
binary, 10 of the 11 builds are equivalent to their one-core capture with only the three default
exceptions, using native-compiled geometry caches. Plan p06 differs on Linux in two precipitation weight datasets
at rounding level (see the table and the next paragraph). Replaying the same rows on the Windows CI binary,
all 11 are equivalent and p06 is bitwise, so the p06 difference is a platform effect on Linux. The `compare.json` hash of each
replay is in the plan's row of [equivalence.md](equivalence.md#hec-example-projects-hec-ras-702).

### BaldEagleCrkMulti2D (first-level release bar)

Equivalence on every stock BaldEagleCrkMulti2D plan at HEC-RAS 7.0.2 is the first-level bar for a
credible release of the unsteady chain. The table covers all 11 registered stock plans. Each one is
compared with a one-core capture on the one-core route; p03 and p06 are refused on the archived 8-core
route. The matching solver rows are kept in the fast-unsteady BaldEagle equivalence matrix.

| Plan | Geometry / flow | Feature | Datasets | Archived 7.0.2 (8 cores) | One core, 7.0.2 | Refused when |
| --- | --- | --- | ---: | --- | --- | --- |
| p01 | g01 / u01 | Storage area to 2D breach, SWE-ELM | 145 | Bitwise | Bitwise | The stock g01 cache is supplied: it lacks the solver-node and weir tables |
| p02 | g01 / u01 | Storage area to 2D breach, Diffusion Wave | 145 | Bitwise | Bitwise | The stock g01 cache is supplied |
| p03 | g09 / u13 | Internal dam breach and gates, single 2D area | 132 | Refused (`input.fingerprint`) | Bitwise (Linux and Windows replays) | The distributed stock g09 cache is supplied (hash differs); the archived 8-core stock row |
| p04 | g13 / u01 | Storage area to 2D with levee connection | 145 | Bitwise | Bitwise | Any input differs from the fingerprint |
| p05 | g03 / u02 | Single 2D area with bridge openings | 160 | Bitwise | Bitwise | Any input differs from the fingerprint |
| p06 | g09 / u03 | DSS6 gridded precipitation and infiltration | 141 | Refused (`input.fingerprint`) | Bitwise on Windows; on Linux, equivalent except two listed precipitation weight datasets | The distributed stock g09 cache is supplied, the DSS6 file differs, or the build lacks DSS support; the archived 8-core stock row |
| p13 | g06 / u07 | PMF, three 2D areas, 1D structures, DSS inputs | 231 | Bitwise | Bitwise | Any input, including the DSS file, differs from the fingerprint |
| p15 | g08 / u12 | Refined-grid coupled 1D/2D dam break | 172 | Bitwise | Bitwise | Any input differs from the fingerprint |
| p17 | g10 / u09 | 2D-to-1D linkage, DSS inputs | 173 | Bitwise | Bitwise | Any input, including the DSS file, differs from the fingerprint |
| p18 | g11 / u10 | Two 2D areas connected by a weir | 157 | Bitwise | Bitwise | Any input differs from the fingerprint |
| p19 | g12 / u11 | Storage area to 2D dam break | 134 | Bitwise | Bitwise | Any input differs from the fingerprint |

Sources: [per-plan stock record](stock-702-plans.md) and the replay `compare.json` hashes in
[equivalence.md](equivalence.md#hec-example-projects-hec-ras-702) for the one-core column. Variant copies outside the stock folder are refused by the
fingerprint checks. The remaining work for this bar is listed in
[known-gaps.md](known-gaps.md#baldeaglecrkmulti2d).

The one-core rows are in the replay manifest (`harness/replay_rows.json`) with the arguments each needs
(`--cores 1 --primary-geometry` for p01, p02, p03, p04, p06 and p19). p06 differs in two datasets under
`/Event Conditions/Meteorology/Precipitation/2D Flow Areas/BaldEagleCr/` (`Cell Weights`, 1 value, largest
difference 1.16e-10; `Face Weights`, 2 values, largest difference 5.8e-11), as measured on Linux, and the same on the
glibc 2.28 CI binary. On Windows the same 11 rows, run from the same manifest on the Windows CI binary of this
release, are 11 of 11 equivalent and p06 is bitwise. The difference is therefore a platform effect on Linux.
The manifest row expects `equivalent`, so the Linux replay reports p06 as `different`; that is the expected
Linux result, limited to exactly these two datasets and values.
The other 81 stock plans have no one-core reference yet.

## Additional HEC-RAS 7.0.2 bundles

| Case | Coverage | Result |
| --- | --- | --- |
| Klawitter p01 (HEC Klawitter 2D tutorial, HEC download) | Five DSS7 discharge hydrographs, five 2D pipe conduits, pond startup | All 152 datasets and both sidecars match. Comparison `b22710dd…` |
| USGS ScienceBase Toro Negro Lower p08 (Sunny Day, u09, g01) | 1D single reach, restart initial conditions, critical-boundary records, downstream normal depth | All 80 datasets match. `.b08` and `.x01` are byte-identical, and the staged restart matches by SHA-256. The native reference is a strict 7.0.2 handoff with automatic core resolution (8 cores recorded). Five controls are rejected before publication: altered restart, missing restart, altered flow, the plan as authored before capture, and an edited geometry cache. This workspace's build replays the bundle bitwise. A downstream fast-unsteady solve on a one-core execution copy matched 46/46 datasets at L1. Qualification `588c7100…`, comparison `56ff07ea…`, controls `76850cc6…`, workspace replay `d1a81ae5…`, record `86f472a2…`. |

Toro Negro Lower p08 runs on the plan as consumed by the native capture, which set `Write Detailed= 1`.
It uses the native-refreshed geometry cache. Cold geometry is not claimed, and the other Toro Negro
plans are refused until each has its own strict capture.

Toro Negro Upper p05 (`RioToroNegroUpperReach.prj`, g01, u04) is pinned to one strict one-core 7.0.2
pre-solve capture of that plan (`--host-processors 1`). Its `p05.tmp.hdf`
(105 datasets) matches with no difference outside the default allowlist, and `.b05` and `.x01` are
byte-identical. The comparison is a single witness with no controls; the result is evidence for the
profile, not a credited ledger row. See [known gaps](known-gaps.md). Parity report `7c813f4f…` ([evidence index](equivalence.md#evidence-index)).

Amite WA3 p01 (same-area 2D, 7.0.2, `wa3-7.0.2-dss6`) is pinned to one strict one-core 7.0.2 pre-solve
capture (host `win702-b`, `--host-processors 1`, `UNET D1/D2 Cores` 1, `PS Cores` 1). With the capture's
consumed plan and geometry carrier, the one-core build gives a `p01.tmp.hdf` of 130 datasets with no
difference outside the three default volatile attributes (two present), `.b01` and `.x01` byte-identical to
the capture, and the external DSS copy equivalent (`compare_bundle.py`, default allowlist, no
container-only difference). The build ran with the committed binary and the fast-preprocess 0.2.0 ledger
(`9207e4be…d3c6`, row `eBFE/Amite_WA3/Amite_WA3.prj/g01`), and the project pin is the capture's
consumed project text (`db812ff1…9a78`); no probe-only binary or synthetic ledger is involved (see
[known gaps](known-gaps.md#amite-wa3-p01-same-area-2d-702)). WA2 (7.0.1) is
byte-identical to the previous binary and equivalent to its native handoff. The comparison is a single
witness with no controls and not a credited ledger row. L1 compare report `46ecd8bb…` ([evidence index](equivalence.md#evidence-index)).

## HEC-RAS 7.0.1 field-scale regression cases

These cases are regression evidence at 7.0.1. They have not been requalified at 7.0.2.

| Case | Coverage | Result |
| --- | --- | --- |
| USGS ScienceBase Siletz River p08 | 99-hour plan, 61,086-cell 2D area, inline discharge, normal depth | All 105 datasets and both sidecars match, using the qualified compiled geometry. [USGS release](https://www.usgs.gov/data/one-and-two-dimensional-hydraulic-models-siletz-river-oregon) · Comparison `a3a617b3…` |
| FEMA eBFE Amite WA2 p01 | Field-scale 2D with DSS6 discharge and precipitation excess, eight normal-depth boundaries, two internal weirs | All 114 datasets and both sidecars match, and both DSS6 inputs match by SHA-256. Comparison `54decaff…` |

## Checks made in this repository

**DSS dependency switch.** The workspace moved from a path build of the DSS reader to the crates.io
release `ras-commander-fast-dss-core = 0.2.0`. Bundles built before and after the switch were
byte-identical for all five outputs of each plan (`.pNN`, `.pNN.tmp.hdf`, `.bNN`, `.xGG`,
`build-receipt.json`):

- BaldEagleCrkMulti2D wet p06, which uses DSS6 gridded precipitation
- Klawitter p01, which uses DSS7 hydrographs

The rebuilt p06 HDF is not byte-identical to the archived 7.0.1-era build. The comparison harness finds
them logically equivalent: 141 datasets, and only the allowlisted `Project Filename` differs. Both
sidecars are byte-identical.

**CLI contract.** Integration tests show that an unqualified project is refused with exit code 3,
that no output or staging directory is left behind, and that input files are unchanged. The tests
also cover the `.prj NN` plan form, missing inputs (exit 2) and output-location guards (exit 1).
(`crates/ras-commander-fast-precompute-cli/tests/cli.rs`)

## Partial and unqualified cases

These cases have component evidence only, or none, and the CLI refuses them.

| Case | Highest recorded outcome | Open |
| --- | --- | --- |
| FEMA eBFE Upper Guadalupe UPGU1 p01 (Region 6 BLE) | Rust DSS7 rainfall, integrated interpolation and normal-depth face fractions match a retained native 6.3.1 handoff. | Full bundle and a 7.0.2 reference |
| Sediment case, p04 | Writer round trip of a native 7.0.2 mobile-bed handoff (123 datasets) | Compiling the bundle from the authored project inputs; only the writer round trip of a native handoff has been run |
| LWI West Fork Calcasieu p01, Upper Calcasieu p06 | Upstream and lateral DSS7 hydrographs and 1D bindings match | Strict native handoff, geometry assembly, sidecars |
| USGS Cayuga Inlet p12 | HEC-RAS 7.0.2 rejects three authored lateral-weir stationing discrepancies | Native handoff on intact inputs |
| USGS Silver Creek p07, Kalamazoo p44 | Preflight only | Kalamazoo uses international feet and was screened out |
| FEMA eBFE Amite WA5 p01, Bosque BLE p02 | Retained native files stop at early plan staging | Complete native handoff |


Steady (`.fNN`) and quasi-unsteady (`.qNN`) plans are outside the scope of this engine. The
FEMA eBFE Pedernales and Denton BLE steady projects serve as rejection controls.

## One-core admission validation

The retained Windows HEC-RAS 7.0.2 pre-solve captures were replayed on a Windows host (`win702-c`).
`harness/compare_bundle.py` ran with its three default volatile attributes for the
eleven BaldEagle cases and six stock regression cases. Verify both sidecars and
the retained capture and executable SHA-256 values in the review package.

The infrastructure batch checks that retained captures outside those legacy
profiles refuse with a verified geometry pin and a feature diagnostic. Its
negative controls also cover an absent pin, a changed ledger, changed compiled
geometry, and an unknown geometry node. Qualify feature compilers in separate
batches with per-case native comparisons.

### Inline-gate loss compiler

The retained cases are w02 (ContExp p01), w03 (p03), and w04 (p04). Replays
use the frozen geometry (ledger source host `win702-a`) as the admission pin and the retained
HEC-RAS 7.0.2 geometry refresh as a carrier dependency for `Last Edited`.
The two differing timestamp sets are p03 (178 cross sections) and p04
(26 cross sections). The Rust compiler takes these values from the supplied
refresh. HEC-RAS timestamp generation remains an open investigation.

Qualify the batch with both sidecars and the unchanged comparator. Run the
eleven BaldEagle and six stock regressions. Check refusal for the mismatched
frozen primary without refresh, malformed timestamps, a hydraulic payload
change, and unqualified feature combinations. This route receives no
cold-run credit.

### Capture-mode equivalence

`harness/compare_capture_modes.py` compares two native pre-solve bundles from
byte-identical inputs, one captured with `pre_solve_stop="poll"` and one with
`pre_solve_stop="solver_create"` (gpt-cmdr/ras-commander#985). It runs the
unchanged `compare_bundle.compare` with `DEFAULT_ALLOWLIST`, then applies one
named exclusion, `CAPTURE_MODE_WALLCLOCK_ATTRS`: the per-area `Data Date` and
`Property Tables Last Computed` attributes under `/Geometry/2D Flow Areas`.
HEC-RAS stamps both with the wall-clock time during 2D preprocessing. A
difference is excluded only when both values parse as HEC-RAS timestamps and
each falls inside its own run's launch/finish window, using the capture host's
UTC offset. Any other difference fails.

The exclusion applies only to this mode gate. It does not change
`DEFAULT_ALLOWLIST` or the fast-precompute admission allowlist, where
`Data Date` remains significant.

### Modified Puls routing

Compare w29 (ModPulsRoutingTes p03, routing active) and w30 (p06,
routing disabled) against the retained native pre-solve handoffs. Stage
the verified frozen geometry as primary. Compare both sidecars and the
temporary plan HDF. The only observed difference between the frozen and
native geometry is the existing `Geometry Time` exception.

The bundle is **CARRIER** for its frozen native geometry. The routing
records come from the authored region and curves. Verify refusal for
unsupported time steps, inconsistent routing cards, an invalid output
location, and unrelated feature sets. Keep the seventeen common regressions
and the three inline-gate cases in the qualification evidence.

**Open investigation — ContExp `Last Edited` origin.** Deterministic
derivation from the frozen inputs and bitwise verification of the 178
p03 and 26 p04 affected rows are required to reclassify that batch as
DERIVED. The ContExp refresh still reads those values from its carrier.

## Provenance-normalised cache admission (G1b)

For the nine rows in [known-gaps.md](known-gaps.md#provenance-normalised-cache-admission-g1b),
`require_geometry` admits a cache whose provenance-normalised fingerprint equals the row's pinned
value. The pinned cache and the batch-2 native post-run cache of each row were exported on
a Windows host and fingerprinted, with no HEC-RAS run. Each pinned cache reproduced its existing exact pin.
The normalised fingerprints of the two caches are equal for all nine rows, including Baxter p02
after the `/Geometry` root `Terrain File Date` was added to the list.

This check covers the cache **input** with HEC-RAS provenance stamps excluded, not byte equality of
the caches. It credits no row. Each row still needs a two-binary bitwise replay against its batch-2
natives. The evidence test is `provenance_pin::tests::g1b_normalised_fingerprints_against_native_caches`
(`--ignored`; it needs native exports that are not distributed).
