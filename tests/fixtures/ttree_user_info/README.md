# TTree UserInfo fixtures

`events.root` and `events-zlib.root` were written by ROOT 6.40.04 and contain
four trees. Each tree contains two ordinary scalar events.

`string-map.root` was written by ROOT 6.40.04 using `make_string_map.C`.
It includes a `TMap` with shared and null values, a map with a non-string
target, and a nested `TList` that references the same string with two link
options. SHA-256 `a55461e235fd5559cb10f91f6fcf8b4cbf62218fff0ab6c623c644289b1dd1bd`.

| Tree | Stored UserInfo |
| --- | --- |
| `absent` | Null `fUserInfo` pointer |
| `empty` | Named `TList` with a unique ID and zero links |
| `events` | Six ordered links to four targets, including two links to the same `TNamed`, a distinct equal-valued `TNamed`, a `TObjString`, and two links to a `TObject` |
| `nested` | A `TObjArray` followed by a link to its enclosed `TNamed` |

The files exercise raw text and option bytes, extended option lengths, persisted
`TObject` unique IDs and status bits, and buffer-local reference tags. The
`nested` tree exercises rejection when resolving a link requires interpreting an
unavailable object's contents.

`parameters.root` contains the six registered `TParameter` specializations,
duplicate names and aliases, a standalone parameter key, and a list with a
safely unavailable `TObjArray` before a named parameter. ROOT verifies the
source dictionary, member size, value and status properties for each
specialization, including the bit patterns of negative zero and a NaN. The
manifest records the raw offsets used by the Rust test to simulate a four-byte
`Long_t` source declaration with ROOT's eight-byte wire representation.

`verify.py --verify` compiles the producer against the pinned ROOT runtime and
reads back the files through ROOT. The C++ verifier inspects the persisted
`fUserInfo` member directly so observing an absent list leaves it absent. The
Python verifier independently inspects the tree payloads and checks the readback
against `manifest.json`. It also generates raw and zlib files with the Rust
writer and verifies their event values and UserInfo through ROOT. Run `--check`
for the ROOT-free manifest and file hash check.

The synthetic `decay-map.root` contains a string-keyed map with two references
to one nested string list and a second list sharing one of its two equal strings. A top-level link also
references that shared string.
Run `root -l -b -q 'make_decay_map.C("decay-map.root")'` with ROOT 6.40.00.
The checked-in file has SHA-256
`a44e06ec2e39cff730a5dfe433d4682576c09ae2a8eb2ffd7b7dd0de7bb3bfb2`.
The path writer tests and `../path_writer/verify_mixed.C` check the copy.

The same oracle independently checks semantic copies of the UserInfo lists and
of the named keys in `../root_keys/directories.root`. It checks exact cycles
and KEEP status, separate key and payload titles, converted physics class
identity from `../physics/physics.root`, and selected link order and aliases.

```sh
python3 tests/fixtures/ttree_user_info/verify.py --check
direnv exec . python3 tests/fixtures/ttree_user_info/verify.py --verify
```

`producer.cxx` accepts `generate <path> raw` or `generate <path> zlib`. After
regenerating either file with the pinned runtime, run `verify.py --record-layout`
in that environment to refresh the manifest. `parameters.cxx` accepts
`generate <path>` for the numeric fixture.

## Mixed collection values

ROOT 6.40.00 produced `mixed.root`. The same TObjString and TMap appear
in a map and in an ordered list with distinct link options. Regenerate it
from the repository root with the following command.

```sh
root -l -b -q 'tests/fixtures/ttree_user_info/make_mixed.C("tests/fixtures/ttree_user_info/mixed.root")'
```

The path writer tests copy these references. `verify_mixed.C` checks
the relocated pointers and options in C++ ROOT.
