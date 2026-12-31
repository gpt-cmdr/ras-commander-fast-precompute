# Usage

## Install

There are no published packages yet. Release assets are made as described in
[releasing.md](releasing.md). Build from source with the pinned toolchain
(`rust-toolchain.toml`):

```text
cargo build --release -p ras-commander-fast-precompute-cli
```

This produces two executables, `fast-precompute` and `fast-precompute-hdf-writer`. Keep them in the
same directory, or point `--writer` or `FAST_PRECOMPUTE_HDF_WRITER` at the writer. A build without
DSS support (`--no-default-features`) refuses every profile that needs DSS input.

## Check a plan

```text
fast-precompute capabilities Project.p01 --report caps.json
fast-precompute capabilities Project.prj 01
```

`<PLAN>` is either a plan file with its `.prj` in the same folder, or a project file and a plan
number. The command runs the full build in a private temporary directory, discards it, and prints a
`fast-precompute-capabilities/v1` report:

```json
{
  "schema": "fast-precompute-capabilities/v1",
  "engine": { "name": "ras-commander-fast-precompute", "version": "0.1.0", "dss": true },
  "input": { "project": "…/Project.prj", "plan": "01" },
  "verdict": "refused",
  "output_written": false,
  "features": [
    { "key": "profile.unqualified", "support": "refused",
      "detail": "unsupported full-bundle build profile" }
  ]
}
```

A plan is supported only when its project, plan number and every fingerprinted input match a
qualified profile. See [validation.md](validation.md) for the qualified plans.

## Build a bundle

```text
fast-precompute build Project.p01 --out NEW_DIR --report build.json
```

The command writes these files into `NEW_DIR`:

| File | Content |
| --- | --- |
| `Project.pNN.tmp.hdf` | Temporary plan HDF that the unsteady solver reads |
| `Project.bNN` | Boundary sidecar (named by plan number) |
| `Project.xGG` | Execution sidecar (named by geometry number) |
| `Project.pNN` | Copy of the plan file |
| `build-receipt.json` | Profile, input fingerprints and outputs |

Rules:

- `NEW_DIR` must not exist and must not be inside the project folder.
- The bundle is staged next to `NEW_DIR` and renamed into place only after it has been verified. A
  refused or failed build leaves nothing behind.
- Input files are never modified. The CLI snapshots the project folder before and after the build
  and fails if anything changed.
- The build report (`fast-precompute-build/v1`) lists each output with its size and SHA-256.
- `--report FILE` needs an existing folder. It cannot name `NEW_DIR` or a path inside it, a project file
  (`Project.*` in the project folder), or an existing file that is not an earlier report. These are checked
  before the build. If the report cannot be delivered, the command exits with 1 and publishes no bundle.

## General 2D route

`--general-2d` accepts any plan inside one feature set. It has no pinned project, plan or fingerprint.

```text
fast-precompute capabilities Project.p01 --general-2d
fast-precompute build Project.p01 --general-2d --out NEW_DIR
```

**Supported.** One 2D flow area with the diffusion wave equations, in US Customary units, with geometry
compiled by HEC-RAS 7.0.2 or 6.6. The bundle is written for the release that compiled the geometry.

| Part | Accepted |
| --- | --- |
| Inflows | Inline `Flow Hydrograph=` ordinates, constant or varying, on external and internal boundary lines |
| Outlets | One or more normal-depth lines, or one `Stage Hydrograph=` line |
| Stage ordinates | One constant stage in 7.0.2; constant or varying in 6.6. Any finite value, below the datum included |
| `Stage Hydrograph Use Initial Stage` | Absent or `-1` in 7.0.2; absent, `-1` or `0` in 6.6 |
| Time step | Fixed, or by the representative-length Courant number |
| Warm-up | `UNET D2 TotalICTime`, `UNET D2 RampUpFraction` and the `UNET` warm-up cards |
| Cores | 7.0.2: any count up to the target host's. 6.6: automatic, or 1 |
| `Run PostProcess` | Absent, `0` or `-1` |
| Project path | Printable ASCII, spaces included. 7.0.2 also accepts POSIX paths |
| Geometry source | `.gNN.hdf` from HEC-RAS, or from `ras-preprocess build-hdf` |

**Refused.** Everything else, with exit code 3 and the key `general_2d.feature` (`host.processors` for a
core count). Nothing is written. The report names the record, table or attribute, and gives the target
host in `host_processors`. A file that cannot be read, or an HDF writer that cannot be started or that fails, is
not a refusal; it exits with 2. That includes a geometry file that the writer cannot read. If no writer is given and
none is beside `fast-precompute`, the command exits with 1. The checks are:

- **Text.** Every record of the project, plan, flow and geometry text is on a known list with a supported
  value. An unknown or repeated record, or a bare carriage return or other control character, is refused.
  A mesh setting must be valid in the global records and in the area records, although only the area value
  is used. A nonzero number too small for its type is refused, not read as zero. Coordinate rows in the geometry
  text may end in spaces, as HEC-RAS pads them; any other trailing character and any short row is refused.
- **Project.** The project declares the selected plan, its geometry and its flow file, each once and outside
  the description.
- **Inventory.** Every group, attribute name and dataset of the compiled geometry is known, with its native
  type and shape. If the geometry names an infiltration layer, all six infiltration tables must be there.
- **Units.** The `Units` attributes are the US Customary ones, on the same tables as in native files. The
  text of the other table attributes (`Row`, `Column` and so on) is copied, not checked.
- **Age.** The compiled `Data Date` equals the mesh date of the geometry text in 6.6. In 7.0.2, which writes
  the time of its own refresh, it is not earlier. In both, `Property Tables Last Computed` is not earlier than
  `Data Date`.
- **Mesh.** The cells, faces and face points agree with each other and with the authored cell points and
  perimeter. No table holds an infinity. A NaN is accepted only where native files write one for a blank: the
  minimum elevation of ghost cells, unset spacings and shifts, uncalibrated roughness classes, and the stations
  of internal faces.
- **Hydraulic tables.** Each cell starts with no volume at its minimum elevation, holds some in every higher
  row, never loses volume, and gains no more than its surface area allows. Each face starts with no area at its
  minimum elevation, which is not below its cells, has some in every higher row, and never has more than its
  length times the depth. In 7.0.2 the elevation of each face point is the end of the face profiles that meet
  there.
- **Roughness.** A calibration region holds exactly the cells whose center is inside the authored polygon,
  and the matching faces. Each of those cells has a value from the region's table. A cell outside the region
  needs only a finite, positive value when the geometry has a land cover layer, because this route does not
  read the layer. Without a layer, every cell outside the region has the default Manning's n.
- **External boundary lines.** The whole line runs on the perimeter or outside it, at most 1 ft plus a tenth of
  the smaller authored cell spacing away. Its faces are the perimeter faces it covers, and no part of them is
  farther than that from the line.
- **Internal boundary lines.** The listed cells cover the whole line, each once. The line stays inside each cell over
  its whole station interval, and passes from one to the next through a face they share. Its face chain runs beside
  the listed cells, and never visits a face or point twice or turns back. It joins the face points nearest to the
  line's ends, or stops at the first point level with the end of the line. It has a face of every listed cell, except
  in an unbroken run of cells at either end of the line that all have the point where the chain stops as a corner.
- **Titles.** None starts with a section heading of the sidecars, because the solver finds sections by
  heading.

**Geometry text from older releases.** HEC-RAS 6.3.1 saves a 2D area without `2D Face Min Length Ratio=` and with
`2D Multiple Face Mann n=0`. Both are accepted. Without the ratio record, the compiled geometry must hold the
HEC-RAS default, `0.05`. The switch must be off in the compiled geometry, whether or not the text has it, and any
text value other than `0` is refused.

**Post-processor.** `Run PostProcess=-1` asks HEC-RAS to post-process after the solve. HEC-RAS 7.0.2 and 6.6 write
the same pre-solve files for `-1` and `0`, and so does this route. The plan copy keeps the record. Nothing in the
bundle runs the post-processor.

**Core counts.** HEC-RAS 7.0.2 writes the host's processor count for an automatic core card (`0`). The
route takes that count from `--host-processors N`, then `FAST_PRECOMPUTE_HOST_PROCESSORS`, then the build
host, on Windows and Linux, with no upper limit of 8. A card above the count is refused, not clamped.
`--cores N` sets every core card, in the plan HDF and in the bundle's plan copy. HEC-RAS 6.6 keeps an
automatic card as `0`.

**Geometry from fast-preprocess.** `ras-preprocess build-hdf` writes the infiltration layer and its tables only
when `--infiltration` names the layer. The route accepts the geometry with both or with neither, but only the
first matches what HEC-RAS compiles for a project with an infiltration layer.

**6.6 project path.** The 6.6 boundary sidecar holds an absolute Windows path. On another system, set
`FAST_PRECOMPUTE_66_PROJECT_FILENAME` as for the pinned 6.6 route.

The evidence and its limits are in
[validation.md](validation.md#general-2d-route) and [known-gaps.md](known-gaps.md#general-2d-route).

## Copy the project with its modified times

HEC-RAS 7.0.2 writes the geometry text file's modified time into the geometry HDF as `Geometry Time` (and
into the `Last Edited` stamp of each structure). `build` checks that the staged geometry text file
(`.gNN`) still has the modified time the geometry HDF recorded, within a whole-quarter-hour UTC offset, and
refuses the plan when it does not. The refusal text says so:

```text
refused: the geometry file's modified time (01Dec2026 09:23:07 UTC) is out of step with the Geometry Time
recorded in the geometry HDF (30Nov2026 21:34:09); no whole-quarter-hour UTC offset reconciles them, which
usually means the project was copied without its modified times. Copy the project with modified times
preserved, or recompute the geometry in HEC-RAS
```

The refusal key stays `input.refused`. The fix is one of two things: copy the project with modified times
preserved (`cp -a`, `rsync -a`, `robocopy /COPY:DAT`, `tar`, or Python `shutil.copy2`), or recompute the
geometry in HEC-RAS, which writes a new `Geometry Time`. A copy that touches the `.gNN` file, such as a
fresh checkout, a download or an editor save, is refused by design.

## Geometry written by fast-preprocess

`fast-precompute build` accepts a geometry HDF written by fast-preprocess 0.2.0 (`ras-preprocess
build-hdf`) for the plans listed in
[equivalence.md](equivalence.md#geometry-written-by-fast-preprocess-020), and refuses every other such
file. Nothing needs to be passed: the engine compares the file's content with the profile's pinned
native cache, ignoring the root attribute `ras-commander Producer` and the stamps the profile masks. The
build report records `"geometry_source": "fast-preprocess"` when that attribute had to be ignored and
`"native"` otherwise.

For 1D geometry, run `ras-preprocess build-hdf --local-tz UTC` on the project and geometry. For 2D
geometry, `build-hdf` also needs a mesh HDF as input: pass it with `--mesh-hdf` (and the project's
`.rasmap` with `--rasmap`). The measured Bald Eagle p18 row used a mesh extracted from the native compiled
`g11` with fast-preprocess's `cold_chain_hdf.py extract`. A mesh written by fast-mesh 0.1.1 was refused by
`build-hdf` (`unexpected mesh envelope File Version "HEC-RAS 7.0.1 June 2026"`), so no row uses one.

The one-core frozen-geometry ledger route (`--cores 1` with `--frozen-geometry-ledger`) refuses a fast-preprocess file
with `one_core.frozen_geometry_pin`. The ledger lists native HEC-RAS caches by SHA-256; it does not list
fast-preprocess output.

To compare such a build with a native handoff, pass the build report to the harness so the four per-area
stamps of a fast-preprocess build are allowed (and only then):

```text
python harness/compare_bundle.py --build-report build.json ...
```

## Host processor count

Native HEC-RAS 7.0.2 writes host-dependent core counts into `/Plan Data/Plan Parameters`
(`1D Cores`, `2D Cores (per mesh)`, `PS Cores`). A plan card of 0 resolves to the host's processor
count, and an explicit card above that count is clamped to it. Both `capabilities` and `build`
write the values for one host count:

```text
fast-precompute build Project.p01 --out NEW_DIR --host-processors 4
```

The count comes from `--host-processors N`, then the `FAST_PRECOMPUTE_HOST_PROCESSORS` environment
variable, then the active processors of the build host. Pass it when the bundle will be solved on a
different host from the one that builds it. `N` must be between 1 and 8. Detection refuses (key
`host.processors`, exit code 3) on hosts with simultaneous multithreading, more than one processor
group, more than 8 processors, or a non-Windows operating system; on those hosts, give `N`. Every
report records the count and its source (`injected`, `environment` or `detected`) under
`host_processors`.

`--general-2d` resolves core counts differently; see [General 2D route](#general-2d-route).

The rule is `min(value, N)` applied to values qualified on 8-processor hosts. Native behavior has
been observed at 8 and 4 processors. See [known-gaps.md](known-gaps.md#host-dependent-core-counts)
for the observed coverage.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Supported, or bundle written |
| 1 | Usage or I/O error, including an existing or misplaced `--out` |
| 2 | Missing or unreadable input |
| 3 | Refused: outside every qualified profile. Nothing was written |

## Compare with native HEC-RAS

Native reference handoffs are produced through RAS Commander, never by calling `Ras.exe` directly.
Compare a Rust bundle against a native handoff:

```text
python harness/compare_bundle.py NATIVE_DIR RUST_DIR Project 01 GG --report parity.json
```

This compares the HDF object inventory, datatypes, shapes, payloads and attributes, applies the
default volatile-attribute allowlist (add scoped exceptions with `--allow OBJECT ATTRIBUTE`), and
hashes both sidecars and the external inputs. An external HDF input whose bytes differ but whose
content is identical with no allowlist is accepted as `container_only`; see
[validation.md](validation.md#container-only-hdf-inputs). Exit codes: 0 equivalent, 1 different,
2 invalid.

To go one step further and solve both bundles with
[ras-commander-fast-unsteady](https://github.com/gpt-cmdr/ras-commander-fast-unsteady) and compare
the results, use `harness/chain_solve.py`.
