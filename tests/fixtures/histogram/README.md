# Dense histogram interoperability

The pinned ROOT 6.40.04 producer writes all 18 combinations of `TH1`,
`TH2` and `TH3` with `C`, `S`, `I`, `L`, `F` and `D` contents. The one-axis
classes use version 3 and the two- and three-axis classes use version 4,
except the `L` classes, which use version 0. The fixture includes regular
and variable axes, flow cells, squared errors and a 64-bit integer above
the exact range of `double`. A `TH1D` also carries a `TNamed` attachment
in its function list.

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
that release. All releases exercise `C`, `S`, `F` and `D`. The 4.04.02
and later files also exercise `I`. The 6.32.20 file adds `L` with concrete
class version 0. The concrete versions in the table apply to the other types.

| CERN producer | Files | Concrete 1D / 2D / 3D | Bases `TH1` / `TH2` / `TH3` | `TAxis` |
| --- | --- | --- | --- | --- |
| [3.05.05](https://root.cern/download/root_v3.05.05.Linux.linuxx8664gcc.tar.gz) | `spectra305.root` | 1 / 3 / 3 | 4 / 3 / 3 | 7 |
| [4.04.02](https://root.cern/download/root_v4.04.02.Linux.linuxx8664gcc.tar.gz) | `spectra404.root`, `spectra404-cs.root` | 1 / 3 / 3 | 4 / 3 / 4 | 8 |
| [5.10.00](https://root.cern/download/root_v5.10.00.linuxx8664gcc-gcc-4.0.tar.gz) | `spectra510.root` | 1 / 3 / 3 | 5 / 4 / 5 | 9 |
| [5.22.00](https://root.cern/download/root_v5.22.00.Linux-slc5_amd64-gcc4.3.tar.gz) | `spectra522.root` | 1 / 3 / 3 | 6 / 4 / 5 | 9 |
| [5.34.38](https://root.cern/releases/release-53438/) | `spectra534.root` | 1 / 3 / 3 | 7 / 4 / 5 | 9 |
| [6.08.06](https://root.cern/releases/release-60806/) | `spectra608.root` | 2 / 3 / 3 | 7 / 4 / 5 | 10 |
| [6.12.06](https://root.cern/releases/release-61206/) | `spectra612.root` | 2 / 3 / 3 | 7 / 4 / 5 | 10 |
| [6.16.00](https://root.cern/releases/release-61600/) | `spectra616.root` | 2 / 3 / 3 | 8 / 4 / 5 | 10 |
| [6.24.04](https://root.cern/releases/release-62404/) | `spectra624.root`, `spectra624-zlib.root` | 3 / 4 / 4 | 8 / 5 / 6 | 10 |
| [6.32.20](https://root.cern/releases/release-63220/) | `spectra632.root` | 3 / 4 / 4 | 8 / 5 / 6 | 10 |

The first four releases share concrete checksums across different base
layouts. Their base entries store a version without a recursive checksum.
froot checks the base dictionaries separately, including their ordered
members. `TH3` v3 has no Y or Z statistics. `TAxis` v7 stores labels but
lacks `fBits2`. The fixtures through 5.22.00 put labels on the first and
last bins of the one-dimensional histograms, leaving a gap.

ROOT 5.22.00 uses `TAttMarker` v2 alongside v1 line and fill attributes.
The transition from 6.12 to 6.16 added `fStatOverflows` in `TH1`. The
derived classes retained their versions but their checksums changed.
All fixtures through 6.12.06 compress the StreamerInfo record even with
file compression disabled. The first three releases use `CS` (raw DEFLATE).
The extra 4.04.02 file also compresses the histogram keys with `CS`.

The writer uses the current class versions. It sets `TObject::kNotDeleted`
on histograms, axes and StreamerInfo objects in these files so that
[older ROOT collection cleanup](https://root-forum.cern.ch/t/root-6-24-08-breakage-accessing-hadd-files-produced-with-v6-30-01/57897)
works when the file closes. Histogram-only files omit tree dictionaries.

### Reproduce the checks

From the repository root, run the [path writer checks](../path_writer/README.md#verify-skims-and-object-output)
with ROOT 6.40.04 to compare all 180 historical histograms. To check copies
with ROOT 5.22 or newer, first export them with Rust. ROOT 5.22.00 reports
checksum warnings for several current dictionaries. Its native comparison
still matches all 15 histograms from that release.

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
argument is ROOT's compression setting. For the early archives use a
compiler compatible with the original C++ ABI. The 3.05.05 and 4.04.02
builds predate `libRIO`. The two 4.04.02 runs use settings 0 and 1.

```sh
c++ -std=c++11 $(root-config --cflags) make_historical.cxx $(root-config --libs) -o "$hist_dir/produce"
"$hist_dir/produce" 62404 "$hist_dir/new624.root"
"$hist_dir/produce" 62404 "$hist_dir/new624-zlib.root" 101
```

These native files include timestamps and identifiers. Regeneration can
change their bytes. The checked-in files have the following SHA-256 hashes.

```text
7e64bc6ff1aff6a2937f8fd0338bf2aadf7d76fc314b9e9df5791a6fb3e23999  spectra305.root
784931230ff073cf558780cd2ef0eb013c0e9a5852ae7689de5fba8f4a10ef65  spectra404-cs.root
770c5d96d5977741f90c7c9ea063e5629698627a8669812aea2f8f0499d7e12f  spectra404.root
57bda9ce5e684c93040c8157481e3c44b6cac60bb2e9ad24b368c9f5e3781fc4  spectra510.root
4db724ea75bf9856f63c211575e33fa16a9f8bfca7127da69a784a66932a8d79  spectra522.root
06047c63097d2bf21b61a06a15a3b87b05914fb8a202b2c850c8fec6442358b1  spectra534.root
2c319029a3d48247d06fc8be330d5453992da18144265938883e6c1d57cce5e7  spectra608.root
568f312f5be5e10b4da7c5a3e77a9a0921b03ab7e51f6916e4e90749e65703a2  spectra612.root
655081ef3dc57f5361d03aeaa0ae24c77c9c7b09cb6e864466e787d5c7c26389  spectra616.root
4bdabd0e4162c3c5668f5f61785569eb8ad952e0243165e2d25e48e598a3f59e  spectra624-zlib.root
7fa476c8dadd1c6267c0dec26c3850d705aa433ed39315d3b8ce49a129dc4941  spectra624.root
e2ca2a6fcade88da1c73c160dae962e178f7607f0ae752a45e7259dc9ebe446b  spectra632.root
```
