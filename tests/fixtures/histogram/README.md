# TH1D interoperability

The pinned ROOT 6.40.04 producer writes ordinary `TH1D` v3 objects,
with `TH1` v8 and `TAxis` v10. The fixture contains variable bins
with weighted fills and squared errors, regular bins without an error
array, and an unsupported histogram with an attached object.
[ROOT histogram streamer](https://github.com/root-project/root/blob/v6-40-04/hist/hist/src/TH1.cxx#L6655)

The independent oracle checks a copied weighted histogram, a copied
regular histogram, and a newly constructed histogram in one nested
directory. It checks name and titles, bin edges, normal and flow bin
contents, and errors.

```sh
root -l -b -q 'tests/fixtures/histogram/produce.C("tests/fixtures/histogram/histograms.root")'
hist_dir=$(mktemp -d)
FROOT_HISTOGRAM_OUTPUT="$hist_dir/roundtrip.root" cargo test --locked --test histogram
root -l -b -q "tests/fixtures/histogram/verify.C(\"$hist_dir/roundtrip.root\")"
```
