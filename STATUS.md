# froot project status

Status as of December 9, 2026, at revision `cfb5e65`.

## Implemented

- **TTree and RNTuple iteration.** Open a local ROOT file with `froot::open` and
  get a dataset by name. Iterate over rows, selected branches or fields, or
  batches. A single typed branch or field can yield individual values or
  slices. The common API accepts ordinary Rust strings and uses default I/O
  options. [Iteration guide](docs/book/guide/iteration.md)
- **Schema-based skimming.** Pass the source schema to `create_tree` or
  `create_rntuple`, apply cuts in a Rust loop, and append accepted rows.
  Support depends on the source layout and destination writer. RNTuple linked
  attributes need explicit range remapping for skims.
  [Writing guide](docs/book/guide/writing.md)
- **Directories and named objects.** Navigate nested directories in an input
  file, declare and revisit directories in a new output file, and use typed
  I/O for supported named objects, including `TObjString` and qualified
  `TH1D` layouts. [Writing guide](docs/book/guide/writing.md)
- **Specialist I/O.** The lower-level APIs expose stored class metadata,
  projected readers, custom codecs, resource limits, and caller-provided I/O
  sources. The verified profile includes selected physics and streamed
  layouts. Supported read codecs are raw, zlib, LZ4, Zstandard, and XZ.
  Writers support raw and zlib. [Specialist reference](docs/book/reference/README.md)

The README is the welcome page. mdBook holds the user guide and specialist
reference, and rustdoc holds the API reference. Hosting is undecided. The
README discloses that Codex wrote most of the implementation and documentation.
[README](README.md) · [Documentation index](docs/README.md)

## GlueX compatibility check on `ernest`

The check used 12 event-file headers across four run periods and three sample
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

## Remaining work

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

1. **Qualify broader historical production coverage.** Compare the full
   downstream Analysis and Thrown Tree workflows across data and Monte
   Carlo samples and multiple run periods.
2. **Skim the complete GlueX TTree.** Qualify the production object branches
   and check that the full skim preserves branch names, types, and values.

Full C++ ROOT compatibility is broader than the GlueX workflow. The
qualified scope covers selected class versions and storage layouts on
x86-64 GNU/Linux. Wider parity requires coverage for more historical
layouts, C++ streamer behavior, object reference graphs, and existing-file
updates. The controlled performance calibration is deferred and the release
performance gates remain open. [Release qualification](docs/research/release-qualification.md)
