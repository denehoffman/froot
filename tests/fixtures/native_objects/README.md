# Native objects and historical layouts

Run `cargo test --locked --test native_objects` to read the checked-in
fixtures and rewrite the named objects in Rust. The default tests require
neither C++ nor Python. Both files use uncompressed keys.

- `native.root` contains 76 keys from ROOT 6.40.04. They cover scalar
  values and arrays, vectors, matrices, lists with shared objects, graph
  errors, polygon histograms, drawing primitives, formulas, fits, efficiencies,
  a chain manifest, an index and sparse and dense clone arrays.
- `trees.root` contains a `TNtuple`, a `TNtupleD` and a tree with long,
  unsigned long, default Float16_t and Double32_t leaves.
- `src/objects/native/dictionaries.rs` holds class declarations exported
  from `native.root`. `star_dictionaries.rs` contains the two STAR classes
  exported from the separately distributed sample below.

## Check with ROOT

```sh
python3 tests/fixtures/native_objects/verify.py --check
python3 tests/fixtures/native_objects/verify.py --verify
```

`--check` verifies hashes with Python alone. `--verify` needs a C++ compiler,
ROOT 6.40.04 with RooFit, `root-config`, rustfmt and Cargo. It re-exports
the dictionaries and asks froot to copy every key to a temporary file.
ROOT opens each file in a separate process and serializes the decoded
objects. The verifier compares key names, class names and those bytes.
Separate processes give both canvases the same initial ROOT palette state.
This checks persisted values, including links between members. It does
not check rendering or formula evaluation.

ROOT also checks the `TNtuple` and `TNtupleD` skims. It verifies the saved
classes, variable counts and rows through `GetArgs()` after selecting every
other entry, and reads an empty `TNtuple`. It also checks the IDs, bounds
and components of dense memberwise `TVector3` and `TLorentzVector` arrays
rewritten from the [memberwise fixture](../clones_memberwise/README.md).

Use `--generate` in place of `--verify` to refresh both fixtures and the
corresponding declarations and hashes. ROOT assigns identifiers and dates,
so regenerating the fixtures can change the hashes.

## Reproduce the comparison with other readers

The [source inventory](../../../docs/research/root-models.md) links the
exact upstream revisions. Set `FROOT_MODEL_SAMPLES` to a directory containing
clean checkouts named `uproot5`, `UnROOT.jl` and `go-hep` at those revisions.

```sh
python3 tests/fixtures/native_objects/scan.py \
    "$FROOT_MODEL_SAMPLES/uproot5" "$FROOT_MODEL_SAMPLES/UnROOT.jl" \
    "$FROOT_MODEL_SAMPLES/go-hep" > docs/research/root-models.md
cargo test --locked --test native_objects upstream_samples -- --ignored
```

The optional test checks branch values from 17 historical ROOT 5 files,
tree indexes, Geant4 histograms and trees, embedded baskets in `issue21.root`
and the CMS NanoAOD sample, two ntuple layouts and various compound
objects. It rewrites the 389-parameter RooFit result and compares its
covariance matrix and global correlations. Opening tree metadata alone
does not establish that all the branches are readable.

## STAR comparison

Place [uproot-issue-418.root](https://github.com/scikit-hep/scikit-hep-testdata/blob/main/src/skhep_testdata/data/uproot-issue-418.root)
in the same sample directory. This is the input to
[uproot's table test](https://github.com/scikit-hep/uproot5/blob/946e53fd66d41e8a6aadb99a25ecdebb7808df40/tests/test_0418_read_TTable.py).
The following commands verify its hash and declarations, rewrite the event
under a shorter key, and compare the names, dtypes and row bytes of all
16 tables with uproot. The output path must be new.

```sh
source_file="$FROOT_MODEL_SAMPLES/uproot-issue-418.root"
python3 tests/fixtures/native_objects/verify.py --verify --star "$source_file"
output="$(mktemp -d)/event.root"
FROOT_STAR_OUTPUT="$output" cargo test --locked --test native_objects star_tables -- --ignored
uv run --with uproot==5.7.9 python tests/fixtures/native_objects/star.py "$source_file" "$output"
```

`--generate --star "$source_file"` also refreshes the STAR declarations.
The STAR test uses the event header v3 and table descriptor v4 layouts.
It covers fixed-width primitive columns, arrays, child datasets and
shared descriptors. Pointer-valued columns and arbitrary experiment-specific
event envelopes need their own codecs.
