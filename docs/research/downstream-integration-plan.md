# froot integration plan for laddu and gluex-rs

Use froot as the Rust ROOT I/O layer beneath laddu and gluex-rs. Keep CERN ROOT
as an independent fixture producer and readback tool. The runtime must continue
to work without a CERN ROOT installation. [froot status](../../STATUS.md) ·
[laddu migration findings](laddu-migration-suggestions.md) ·
[GlueX backend requirements](gluex-backend-requirements.md)

| Stage | Work and acceptance |
| --- | --- |
| Historical flat-tree reader | Open original native ROOT 6.40.00, laddu/oxyroot 6.30.02, and AmpTools 6.30.06 specimens. Check exact types, counted-array boundaries, and late projected reads. Then qualify 6.32.20 and 6.24-era GlueX and uproot containers against the production layouts. Admit wire versions independently and keep the 6.40.04 corpus passing. |
| Independent scalar output | Declare a TTree from an ordered set of named scalar branches and append caller-owned typed slices. Use the same API for laddu event output and scalar FSRoot `nt` trees. Verify schema, exact integer IDs, signed weights, and multiple appends in C++ ROOT. Include empty output and failed publication cases. |
| Mixed counted output | Extend declarations with counted branches and a shared count leaf. Verify AmpTools `kin` output, including the beam scalars and signed weights, with ROOT, uproot, and the Hall D reader. Keep GlueX naming and polarization conventions in the adapter. |
| Native GlueX input | Qualify unsigned counters such as `NumBeam`, the production object and split branch layouts, and UserInfo maps. Compare projected analysis and thrown events against uproot, including shared-object indices and empty collections. Qualify the historical polarization histograms against ROOT bin and error readback. |
| Downstream pilots | Start with a laddu projected reader and a scalar FSRoot round trip. Keep the thread-confined froot handle in an owning worker and send owned batches over bounded channels. Test ordering, exact scalar types, errors, early drop, and finalization through the public downstream entry points. |
| Release adoption | Resolve XZ codec coexistence, licensing and package distribution, supported wheel targets, and destination replacement and abort behavior. Decide which legacy readers must be able to consume new output and qualify that contract. Compare performance and retain the existing backend until parity is established for its supported workflows. |

The first two stages can land independently in froot. The native Analysis
and Thrown Tree migration depends on the production branch and UserInfo
checks. Calibration remains deferred.

## Local implementation

- The reader opens the original 6.40.00, 6.30.02, 6.30.06 and uproot 6.24.00 regression
  fixtures. On the local 6.32.20 GlueX Analysis Tree, ROOT readback matched
  froot's eight-entry projected skim of `NumBeam` and `Beam__PID`. ROOT also
  matched 82 vectors across the two measured charged-particle branches after
  froot gained support for the file's `TStreamerInfo` v9 framing. froot read
  all 150 branches across the bounded eight-entry sample.
- Scalar declarations and batch appends passed ROOT readback, including
  empty output, mixed float widths, and exact unsigned IDs.
- The mixed declaration wrote a `kin` tree without a source file. ROOT and
  uproot verified the four dependent leaves share `NumFinalState`, and the
  Hall D reader recovered four events with the expected particle vectors and
  signed weights. [Writer guide](../book/guide/writing.md#write-a-ttree-from-scalar-columns)
- froot recovered the native position-to-name and position-to-PID maps,
  `MiscInfoMap` target center, and `ParticleNameList`. C++ ROOT independently
  confirmed those metadata targets. [UserInfo reference](../book/reference/objects.md#read-ttree-userinfo)
- A Rust-only laddu pilot sent two owned event batches from a worker through
  a one-slot channel, stopped on early receiver drop, and wrote the exact
  IDs and weights. The combined build enabled froot's zlib, LZ4, and Zstandard
  codecs alongside oxyroot.

Production backend switches still need workflow-level parity and a release
profile. The bounded ernest follow-up read 133 branches of an original
wide-offset 6.24.04 Analysis Tree and verified a projected skim in C++ ROOT.
It also round-tripped all 17 original polarization histograms from 6.16.00
and 6.26.06 files. A second pass compared every branch across the first and
last eight entries per original file, with data, accepted Monte Carlo, and
generated Monte Carlo from four run periods. C++ ROOT matched the types and values of
primitive leaves, vector collections, and the stored string map pairs.

froot then skimmed all branches of the same 12 files. Each skim kept
eight entries and copied the tree's UserInfo. ROOT checked every output
branch, the string maps, the nested lists in `DecayProductMap`, and
`ParticleNameList` where present. The same writer accepts declared object
columns and normalizes memberwise clone arrays to objectwise storage.
[Mixed skims](../book/guide/writing.md#keep-selected-ttree-entries)

Historical fixtures extend the reader checks to ROOT 5.34.38, 6.08.06, and
6.12.06. Full workflow validation, native platform qualification, and
release distribution remain open.
[Project status](../../STATUS.md)
