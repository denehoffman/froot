# TTree vectors of TLorentzVector

ROOT 6.40.04 with the checked-in collection dictionary writes eight events
across three baskets. It writes the same empty and changing collections at
requested split levels 0 and 99, plus a standalone vector key. Both branches
use the ordinary objectwise layout and have no child branches. The oracle
checks branch declarations, original element order, all four coordinates,
and the independent `TObject` bases. It also reopens fresh Rust output for
both the branch and standalone-key layout through ROOT.

```sh
direnv exec . python tests/fixtures/ttree_lorentz_vectors/verify.py --generate
direnv exec . python tests/fixtures/ttree_lorentz_vectors/verify.py --verify
python tests/fixtures/ttree_lorentz_vectors/verify.py --check
```
