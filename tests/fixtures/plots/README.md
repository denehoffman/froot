# Labeled axes, profiles and graphs

The same [producer](produce.C) runs with [ROOT 6.24.04](https://root.cern/releases/release-62404/)
and [ROOT 6.40.04](https://root.cern/releases/release-64004/). It writes an
uncompressed file with a fixed internal name using ROOT reproducible mode.

| Fixture | Release | SHA-256 |
| --- | --- | --- |
| `plots624.root` | 6.24.04 | `b4a1d12ce8563c777a48085162727eb3e8ad342443ffa2f110e3473cc2a8ac3d` |
| `plots.root` | 6.40.04 | `4fa6297990693c73f2b3a135aa741ae141585340c5ef034377482b7985f27daf` |

- The `TH3I` stores sparse X and Z labels, a fully labeled Y axis and
  repeated ROOT class references. The X labels are in reverse bin order.
- The three profiles exercise variable axes, weights, measurement limits,
  underflow and overflow, and different error policies. The verifier
  compares all cells, raw sums, effective entries, errors and moments.
- The graphs include unsorted and repeated X values, an empty graph,
  symmetric and asymmetric errors, plotting limits and saved `TH1F` axes.
  A graph with an attached object tests rejection.
- `TGraph` v4 lacks the drawing options stored in v5. `TGraphErrors` and
  `TGraphAsymmErrors` kept v3 across the base change. Their checksums and
  point counter declarations distinguish those layouts.

## Verify

From the repository root, the pinned [path writer checks](../path_writer/README.md#verify-skims-and-object-output)
run `verify.C` on the fresh froot outputs. With default features, the
6.24.04 input is copied using zlib and the modern input uses raw storage.
Both outputs include independently constructed examples. Rust tests also
run with all compression features disabled.

```sh
python3 -B tests/fixtures/path_writer/verify.py --skims
```

For independent readback in a matching 6.24.04 shell, export fresh froot
files to an empty temporary directory and compile the verifier.

```sh
out=$(mktemp -d)
FROOT_SKIM_OUTPUT="$out" cargo test --locked --test plots
c++ $(root-config --cflags) tests/fixtures/plots/verify.C $(root-config --libs) -o "$out/verify"
"$out/verify" "$out/plots624.root"
```

## Regenerate

Run this command with pinned ROOT 6.40.04 from the repository root.

```sh
root -l -b -q 'tests/fixtures/plots/produce.C("tests/fixtures/plots/plots.root")'
```

In the matching 6.24.04 shell, use the compiled entry point.

```sh
out=$(mktemp -d)
c++ $(root-config --cflags) tests/fixtures/plots/produce.C $(root-config --libs) -o "$out/produce"
"$out/produce" tests/fixtures/plots/plots624.root
```
