# froot project status

Updated December 2026.

## Implemented

- **TTree and RNTuple iteration.** Open a local ROOT file with `froot::open` and
  get a dataset by name. Iterate over rows, selected branches or fields, or
  batches. A single typed branch or field can yield individual values or
  slices. TTree lazy rows read values on demand. Grouped views can flatten
  counted arrays and follow indices into other collections. The common API
  accepts ordinary Rust strings and uses default I/O options. [Iteration guide](docs/book/guide/iteration.md)
- **Schema-based skimming.** Pass the source schema to `create_tree` or
  `create_rntuple`, apply cuts in a Rust loop, and append accepted rows.
  A TTree can mix primitive leaves, counted arrays, and unsplit physics
  object branches. Copy tree metadata explicitly with `copy_user_info`.
  RNTuple linked attributes need explicit range remapping for skims.
  [Writing guide](docs/book/guide/writing.md)
- **Directories and named objects.** Navigate nested directories in an input
  file, declare and revisit directories in a new output file, and use typed
  I/O for `TObjString`, `TNamed`, numeric `TParameter` values and 18 dense
  histogram classes across one, two and three dimensions. Labeled axes,
  weighted profiles and graphs with symmetric or asymmetric errors work
  with the same object API.
  [Supported classes](docs/book/reference/objects.md#typed-named-objects)
- **Specialist I/O.** The lower-level APIs expose stored class metadata,
  projected readers, custom codecs, resource limits, and caller-provided I/O
  sources. The verified profile includes selected physics and streamed
  layouts. Readers and writers support raw, zlib, LZ4, Zstandard and XZ.
  The LZ4 writer uses fast mode. [Specialist reference](docs/book/reference/README.md)

The README is the welcome page. mdBook holds the user guide and specialist
reference, and rustdoc holds the API reference. Hosting is undecided. The
README discloses that Codex wrote most of the implementation and documentation.
[README](README.md) · [Documentation index](docs/README.md)

## Initial GlueX compatibility check on `ernest`

The check at revision `cfb5e65` used 12 event-file headers across four run periods and three sample
types, four polarization files, and small controls written with ROOT 6.40.04.
Event and histogram contents stayed on `ernest`. The temporary files were removed
after the check.

| Check | Result |
| --- | --- |
| Original event files | Sampled data and Monte Carlo use ROOT 6.24.04 or 6.32.20. Direct froot opens of representative s17 data and generated Monte Carlo stopped at the file header. |
| Original polarization files | All four contain `TH1D` keys and use ROOT 6.16.00 or 6.26.06. froot rejected all four at the file header. |
| Six-branch scalar skim | ROOT copied 24 real entries into a fresh 6.40.04 file. froot kept every third entry. C++ ROOT reopened the output and confirmed that the eight selected rows matched across all six branch names, types, and values. |
| Full event schema | froot discovered all 150 branches in a 6.40.04 clone containing zero entries. Preparing a row scan stopped at `Beam__PID`, an `Int_t` array counted by `NumBeam`. The original schema also contains 22 `TClonesArray` branches and one `TLorentzVector` branch whose round trips were untested in this check. |
| Rewritten polarization histogram | ROOT 6.40.04 rewrote `hPol0` into a fresh file. froot rejected the `TH1D` class dictionary during read, before a write or bin comparison could run. |

At the checked revision, the container reader admitted the ROOT 6.40.04 file
version. Rewriting these controls isolated two additional gaps at that version.
The six-branch result verifies the scalar skim workflow, and the 150-branch
result verifies schema discovery up to row-scan preparation.
[File header version check](src/container.rs#L55)

## Follow-up compatibility checks

The [downstream integration plan](docs/research/downstream-integration-plan.md)
combines these findings with the laddu and gluex-rs investigations.

Since the ernest check, the reader has opened original flat-tree files from
ROOT 6.40.00, laddu/oxyroot 6.30.02, and AmpTools 6.30.06. On the local
ROOT 6.32.20 GlueX run 31057 file it discovered 22,079 entries and read early
scalar data. [Historical TTree fixtures](tests/fixtures/ttree_legacy/README.md)

The unsigned `NumBeam` counter and its `Beam__PID` array now round-trip in a
projected skim. C++ ROOT verified both branches across eight entries read
directly from the local GlueX file. [Counted TTree fixtures](tests/fixtures/ttree_counted/README.md)

The reader also accepts the historical `TStreamerInfo` v9 framing used by
that file. C++ ROOT matched the lengths, order, and exact coordinates of 82
vectors from the two measured charged-particle object branches in eight entries.

The follow-up on ernest opened an original wide-offset ROOT 6.24.04 s18
data file and read all 133 branches across eight entries. ROOT confirmed
the selected scalar types, exact event IDs, and counted PID values after
froot wrote a projected skim. The separate narrow fixture was made using
CERN ROOT 6.24.04. [Historical TTree fixtures](tests/fixtures/ttree_legacy/README.md)

ROOT independently reopened all 17 histograms across the four original
polarization files after froot rewrote them. Edges, bin contents and errors,
flow bins, and entry counts matched. The input class profiles were
`TH1D` v2 and v3, with `TH1` v8 and `TAttMarker` v2. All original inputs
and sample outputs stayed on ernest.

A second bounded production check covered 12 original files across f18, s17,
s18, and s20. The real data used ROOT 6.24.04 and 6.32.20, and the two Monte
Carlo samples used 6.32.20. froot projected every branch of the Analysis and
Thrown Trees for the first and last eight entries per file. ROOT independently
matched 55,921 primitive values with their stored types, 12,693 vectors
including the contents of `TClonesArray` branches, and 454 stored map pairs
across the files. The map comparison counted each file once. The comparison
included array lengths and order and preserved exact integer and floating
point values.

### Skimming every branch and reading older ROOT releases

On ernest, froot kept eight events from each of the 12 original files and
copied the complete set of branches and UserInfo links. PyROOT compared the
96 output rows with their sources. Every branch matched, including unsigned
event identifiers, counted arrays, vectors and clone arrays. The trees had
between 14 and 170 branches each.
The metadata comparison included string maps, the lists of decay products
stored in `DecayProductMap`, and `ParticleNameList` where present. The files
stayed on ernest. The comparison covered a bounded sample of each dataset.

The four polarization files also passed a repeat check of all 17 histograms.
The output directory lists keys in sorted order. Comparisons by key name
matched the bin edges, contents, errors, and flow bins.

CERN ROOT 5.34.38, 6.08.06, and 6.12.06 produced small independent fixtures.
ROOT 6.40.00 read back the original files and the froot skims, including
mixed physics branches, a UserInfo map, and weighted `TH1D` histograms.
[Reproduction instructions](tests/fixtures/ttree_legacy/README.md)

The dense histogram checks cover 108 objects in seven files from ROOT
5.34.38, 6.08.06, 6.12.06, 6.16.00, 6.24.04 and 6.32.20. Both 6.24.04
files exercise all 15 native classes, one with zlib and one uncompressed.
The original producer releases and ROOT 6.40.04 independently compared
each froot copy with its source, including flow bins, errors and statistics.
[Histogram fixtures](tests/fixtures/histogram/README.md#historical-releases)

ROOT 6.24.04 and 6.40.04 both produced and read back labeled histograms,
three profile dimensions and all three supported graph classes. Checks
include raw and zlib output, errors, weights, flow cells, sparse labels
and saved graph axes. [Plot fixtures](tests/fixtures/plots/README.md)

ROOT 6.40.04 reopened files written with all four compression algorithms.
For each file it checked 48,000 entries in a TTree and an RNTuple, the
compression settings and a labeled histogram.
[Codec checks](tests/fixtures/codec_profiles/README.md#writer-readback)

The [portable test workflow](.github/workflows/portable-tests.yml) covers
64-bit x86 and Arm on Linux, macOS and Windows. Both Linux jobs passed
[at 5880d6e](https://github.com/denehoffman/froot/actions/runs/49929412758).
Both macOS and both Windows jobs stopped at the same assertion comparing
two spellings of a temporary directory path. The test now canonicalizes
both paths. Native verification of the fix is pending.

## Remaining work

- **Validate the downstream workflows.** The sampled skims cover the
  production layouts checked so far. A backend switch still needs end-to-end
  comparisons in laddu and gluex-rs, including their event selections,
  polarization lookups, and analysis outputs.
- **Finish release adoption.** The audited XZ backend and oxyroot require
  different native packages with the same Cargo `links` value. The
  combined build works with froot features `zlib,lz4,zstd`. A build with froot
  XZ enabled needs one native provider or a coordinated oxyroot removal.
- **Track performance separately.** Controlled TTree and RNTuple calibration
  is deferred for 0.1.0. The full qualification milestones remain open.
  [Release qualification](docs/research/release-qualification.md)

Wider C++ ROOT parity requires more historical class layouts, custom C++
streamer behavior, object reference graphs, and existing-file updates.
