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
