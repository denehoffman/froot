# Historical TTree fixtures

The fixtures use unmodified producer bytes. ROOT 6.40.00 independently
reopened the laddu and AmpTools files and verified their entry counts and
values used in the test.

| File | Producer | Stored version | SHA-256 |
| --- | --- | ---: | --- |
| `indexed.root` | CERN ROOT 6.40.00 running `root -l -b -q 'make_indexed.C("indexed.root")'` | 64000 | `5622484bf9dacb5a08c5c0315b3e5ebf9668caf260825717801595dd3b06face` |
| `laddu.root` | laddu `d204a7a2` RootSink with oxyroot 0.1.25 and the data in [make_laddu.rs](make_laddu.rs) | 63002 | `537be5725c5e124a031dcfc2c10ab8b585aaeaad595a4c0c7f774133f3eda1a9` |
| `amptools.root` | Existing `tests/fixtures/amptools_native_float_arrays.root` from gluex-rs `f91a000` | 63006 | `edbad8b6481873286426309c55fd3d737ac85e925a4d360d02d10a2d18a3e718` |
| `uproot-original.root` | uproot 5.7.7 running [make_uproot.py](make_uproot.py) | 62400 | `96411f0171bb1b321261b060faffc3c72af83fa8215a64c84076a5b4458176d6` |
| `native624.root` | CERN ROOT 6.24.04 running [make_native624.cxx](make_native624.cxx) | 62404 | `f1160a2e946c4b1a1d32093a1f88c08b8f4955f5337fd1ae87c959d173783163` |

To reproduce the laddu schema and values, run `make_laddu.rs` as the main
binary of a Cargo package with a path dependency on `crates/laddu-data` in
that checkout. Pass a new destination filename. ROOT files may contain
producer timestamps and identifiers.

The indexed fixture tests positional iteration in the presence of a
`TTreeIndex`. The laddu fixture covers `TAttMarker` v2, zero-feature
`TIOFeatures` v1, counted object references in the leaf inventory, and
late reads of unsigned IDs above `2^63 - 1`. The AmpTools fixture covers
legacy counted Float_t arrays and zlib-compressed `TStreamerInfo` v9 metadata.
The uproot fixture has zero-filled space after the directory's last live key.
The test exercises exact signed weights and unsigned IDs, and rejects a
nonzero byte in that reserved space.

Build the 6.24.04 producer with that release's `root-config --cflags --libs`
and run it with the output filename. Its seven entries exercise unsigned
counters, counted PID arrays, signed weights, and full-width event IDs. The
same file contains a weighted `TH1D` with variable bin boundaries and both
flow bins. [ROOT 6.24.04 release](https://root.cern/releases/release-62404/)

`partial.root` was produced by CERN ROOT 6.40.04 with
`make_partial.C`. It has a three-entry tree and an additional branch with
one stored entry. Its SHA-256 is
`0529b838fb7b4b2730fdcf0a9889c4d518ec956251e937073dba0c9f6170cd79`.
