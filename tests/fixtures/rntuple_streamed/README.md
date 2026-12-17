# ROOT-streamed RNTuple physics fields

ROOT 6.40.04 writes `producer.root` with a native integer field and two explicit
`RStreamerField` targets, TLorentzVector version 4 and TVector3 version 3. The
producer uses three cluster groups and small raw pages. Every streamed value
crosses a byte-column page boundary.

The oracle checks each descriptor and the dataset's embedded StreamerInfo
dictionary. It follows the index and Byte columns to read each stored class
body into a fresh ROOT buffer, verifies complete consumption, and checks all
coordinates, TObject IDs, and the complete persisted status bits, including
those of the embedded TVector3. It also reads both files through ROOT's ordinary RNTuple reader.
The Rust tests cover ROOT input, froot output from shared record batches, and
a changed class-body version with an intact page checksum.

Run these commands from the repository development shell.

```sh
python3 tests/fixtures/rntuple_streamed/verify.py --verify
cargo test --locked --offline --no-default-features --test rntuple_streamed
```

Use `--check` for the checked-in producer checksum without ROOT.
Use `--generate` to replace the ROOT fixture and manifest or `--record-layout`
to refresh the manifest for the existing fixture. ROOT timestamps its blob
records when regenerating the producer.
