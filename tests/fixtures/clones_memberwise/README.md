# Dense memberwise TClonesArray qualification

Ticket [#36](https://github.com/denehoffman/froot/issues/36) reads dense
memberwise bypass arrays as standalone keys and unsplit TBranchObject events.
`producer.cxx` uses ROOT 6.40.04 from the repository flake. It sets bypass on
TClonesArray 4 and reapplies it before each event fill after branch creation.
Fresh ROOT readback checks the bypass state, class versions and checksums,
names, lower bound, IDs, slot counts, order and all coordinates. The event
counts `[0, 3, 1, 5, 0, 2, 4, 1, 0]` span three baskets per branch.

The Python verifier checks the persisted array header and each action group
against the committed bytes. For TVector3 3, the groups contain TObject 1,
then `fX`, `fY` and `fZ`. TLorentzVector 4 groups contain TObject 1, then
individually counted TVector3 3 values for `fP`, then `fE`. Each group spans
all slots. The memberwise payload begins immediately after the array's signed
extent and lower bound. The manifest records the key and basket positions,
header and action offsets, and offsets for mutations of the count, embedded
version and a later event's bypass bit.

```sh
direnv exec . python3 tests/fixtures/clones_memberwise/verify.py --generate
direnv exec . python3 tests/fixtures/clones_memberwise/verify.py --verify
python3 tests/fixtures/clones_memberwise/verify.py --check
```

Rust tests require no ROOT. They check the same values and persistent collection
properties as the objectwise fixture, including the raw status bit for each
transport. They also exercise exact codec selection, incomplete output, and
error context for a malformed slot or event.
