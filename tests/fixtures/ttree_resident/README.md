# TTree resident baskets

`produce.cxx` writes two ROOT 6.40.04 trees. In `autosave.root` the scalar
`x` has external baskets for rows 0–2 and 3–6, followed by a resident basket
for rows 7–11. The counter `n` and array `a[n]` live entirely in the tree.
Both store explicit offsets for each entry. The producer enables them on
`n` before filling, using the standard `TBranch` streamer.
In `detached.root` the tree has no directory while it fills. All 240 rows
are in the compressed tree key. The `x`, `n` and `a` branches have 6, 1
and 10 resident baskets respectively. The same rows also carry a
`std::vector<double>` and a `TClonesArray` of `TVector3`. The first
collection is empty, so resolving the element type requires reading the
resident entry header even when there are no elements.

The older producers run `make_historical.cxx` with 120 rows. The first
argument must match `gROOT->GetVersionInt()`. The second is the output path.

| Producer | File | `TTree` | `TBranch` | File compression |
| --- | --- | ---: | ---: | --- |
| 3.05.05 | `auto305.root` | 9 | 8 | CS |
| 4.00.08 | `auto400.root` | 12 | 9 | off |
| 4.04.02 | `auto404.root` | 15 | 10 | off |
| 5.10.00 | `auto510.root` | 15 | 10 | CS |
| 5.22.00 | `auto522.root` | 16 | 11 | off |

Both producers store `x = 100 + i`, `n = i % 6` and `a[j] = 10*i + j + 0.5`.
The Rust tests compare every value and check that reading only the resident
tail requires no further I/O. The [ROOT verifier](verify_resident.C) checks
the source files and every seventh row of the detached tree after a froot
skim. Run the following from the repository root.

```sh
cargo test --locked --test ttree_resident
python3 tests/fixtures/path_writer/verify.py --skims
```

To regenerate the two current files, run the producer in an empty directory.

```sh
c++ $(root-config --cflags) /path/to/produce.cxx $(root-config --libs) -o produce
./produce
```

[TBasket::Streamer](https://root.cern.ch/doc/master/TBasket_8cxx_source.html#l00979)
writes resident offset tables before the buffer. The buffer starts with a
second key, and offsets include that key. The last entry ends at `fLast`.
A header-only copy and an empty trailing basket add no rows.

The checked-in files have these SHA-256 hashes. ROOT writes timestamps and
identifiers, so regeneration can change the bytes.

```text
7bfb1876dec4cb8efaa9323a501b1bfce16ac0e97d05bfc203ee79ab46bda274  auto305.root
5078b373c6d924b493b4a2033db806c77e7e3c915d39f9aeef1f7ce5b1912131  auto400.root
0214377f7080c1d2753744d88e48d89b29da7112d1099f1d41a904df59043c12  auto404.root
b35634edaf72188c7cc93e0b6de9a48b08a7d804863eef9d79e5b8b5382345fd  auto510.root
dd8cd41ee4180e830f24964496385cad016b987ae465d7e3a716f151452040e4  auto522.root
521e70409cfbf4793b6159a7789106b1f976bf75f42b07481a2598b4d0631738  autosave.root
1f781c35ec2d12084c21897759ddec78f3a7f9df70db258fc183ad27430d8856  detached.root
```
