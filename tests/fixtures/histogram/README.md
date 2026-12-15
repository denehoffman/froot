# Dense histogram interoperability

The pinned ROOT 6.40.04 producer writes all 18 combinations of `TH1`,
`TH2` and `TH3` with `C`, `S`, `I`, `L`, `F` and `D` contents. The one-axis
classes use version 3 and the two- and three-axis classes use version 4,
except the `L` classes, which use version 0. The fixture includes regular
and variable axes, flow cells, squared errors and a 64-bit integer above
the exact range of `double`. A `TH1D` with an attachment tests rejection.

[ROOT histogram streamer](https://github.com/root-project/root/blob/v6-40-04/hist/hist/src/TH1.cxx#L6655)

The independent verifier compares every native cell, bin error, axis
edge, axis title and aggregate statistic between the ROOT original and
the Rust copy. It also opens new `TH1D`, `TH2F` and `TH3I` values.
The [path writer checks](../path_writer/README.md) run this verifier
as part of the ROOT corpus.

```sh
root -l -b -q 'tests/fixtures/histogram/produce.C("tests/fixtures/histogram/histograms.root")'
hist_dir=$(mktemp -d)
FROOT_HISTOGRAM_OUTPUT="$hist_dir/roundtrip.root" cargo test --locked --test histogram
root -l -b -q "tests/fixtures/histogram/verify.C(\"$hist_dir/roundtrip.root\")"
```

## Historical releases

Each file contains a line, a plane and a cube for each native bin type in
that release. All six releases exercise `C`, `S`, `I`, `F` and `D`. The
6.32.20 file adds `L` with concrete class version 0. The concrete versions
in the table apply to the other five bin types.

| CERN producer | Files | Concrete 1D / 2D / 3D | Bases `TH1` / `TH2` / `TH3` | `TAxis` |
| --- | --- | --- | --- | --- |
| [5.34.38](https://root.cern/releases/release-53438/) | `spectra534.root` | 1 / 3 / 3 | 7 / 4 / 5 | 9 |
| [6.08.06](https://root.cern/releases/release-60806/) | `spectra608.root` | 2 / 3 / 3 | 7 / 4 / 5 | 10 |
| [6.12.06](https://root.cern/releases/release-61206/) | `spectra612.root` | 2 / 3 / 3 | 7 / 4 / 5 | 10 |
| [6.16.00](https://root.cern/releases/release-61600/) | `spectra616.root` | 2 / 3 / 3 | 8 / 4 / 5 | 10 |
| [6.24.04](https://root.cern/releases/release-62404/) | `spectra624.root`, `spectra624-zlib.root` | 3 / 4 / 4 | 8 / 5 / 6 | 10 |
| [6.32.20](https://root.cern/releases/release-63220/) | `spectra632.root` | 3 / 4 / 4 | 8 / 5 / 6 | 10 |

The transition from 6.12 to 6.16 added `fStatOverflows` in `TH1`. The
derived classes retained their versions but their checksums changed.
All six releases store `TAttMarker` v2. The reader checks each member,
base version and checksum against the expected layout before reading the
corresponding frames. The first three releases compress the StreamerInfo
record even with file compression disabled.

The writer uses the current class versions. It sets `TObject::kNotDeleted`
on histograms, axes and StreamerInfo objects in these files so that
[older ROOT collection cleanup](https://root-forum.cern.ch/t/root-6-24-08-breakage-accessing-hadd-files-produced-with-v6-30-01/57897)
works when the file closes. Histogram-only files omit tree dictionaries.

### Reproduce the checks

From the repository root, run the [path writer checks](../path_writer/README.md#verify-skims-and-object-output)
with pinned ROOT to compare all 108 historical histograms. To check the
copies with their own producer release, first export them with Rust.

```sh
hist_dir=$(mktemp -d)
FROOT_SKIM_OUTPUT="$hist_dir" cargo test --locked --test histogram
```

In a shell with ROOT 6.24.04 and a matching compiler, run the following
commands from `tests/fixtures/histogram`. Use C++11 or newer for ROOT 5,
and the release's required standard for ROOT 6.

```sh
c++ -std=c++11 $(root-config --cflags) verify_historical.C $(root-config --libs) -o "$hist_dir/compare"
"$hist_dir/compare" spectra624.root "$hist_dir/spectra624.root"
"$hist_dir/compare" spectra624-zlib.root "$hist_dir/spectra624-zlib.root"
```

To regenerate the source files in scratch space, use the same release's
`root-config`. The producer checks the numeric version. The optional last
argument is ROOT's compression setting.

```sh
c++ -std=c++11 $(root-config --cflags) make_historical.cxx $(root-config --libs) -o "$hist_dir/produce"
"$hist_dir/produce" 62404 "$hist_dir/new624.root"
"$hist_dir/produce" 62404 "$hist_dir/new624-zlib.root" 101
```

These native files include timestamps and identifiers. Regeneration can
change their bytes. The checked-in files have the following SHA-256 hashes.

```text
06047c63097d2bf21b61a06a15a3b87b05914fb8a202b2c850c8fec6442358b1  spectra534.root
2c319029a3d48247d06fc8be330d5453992da18144265938883e6c1d57cce5e7  spectra608.root
568f312f5be5e10b4da7c5a3e77a9a0921b03ab7e51f6916e4e90749e65703a2  spectra612.root
655081ef3dc57f5361d03aeaa0ae24c77c9c7b09cb6e864466e787d5c7c26389  spectra616.root
4bdabd0e4162c3c5668f5f61785569eb8ad952e0243165e2d25e48e598a3f59e  spectra624-zlib.root
7fa476c8dadd1c6267c0dec26c3850d705aa433ed39315d3b8ce49a129dc4941  spectra624.root
e2ca2a6fcade88da1c73c160dae962e178f7607f0ae752a45e7259dc9ebe446b  spectra632.root
```
