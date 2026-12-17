# Streamer dispatch: versions, checksums, and transport context

Research date: 2026-10-11. Exact reference release: ROOT `v6-40-04`. This note records constraints for the extensible-streamer/class-version design session. It does not select registration, precedence, ambiguity, or fallback policies. No producer experiments or implementation were performed.

## Identifiers live at different levels

`TStreamerInfo` serializes its class name through `TNamed`, its `UInt_t fCheckSum`, its `Int_t fClassVersion`, and its array of member/base descriptions. Its own serialization version (currently `TStreamerInfo` version 10) is distinct from the described class version. On read ROOT separately records the original on-file class version before later runtime reconciliation. [Exact declaration](https://github.com/root-project/root/blob/v6-40-04/io/io/inc/TStreamerInfo.h#L87-L102), [metadata read/write](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfo.cxx#L5608-L5711).

The checksum describes class schema: ROOT computes it from the class name, bases, and persistent member names/types and related schema details, with legacy algorithms for backward compatibility. It is not a checksum of the serialized object data or executable streamer body. Consequently, a schema checksum alone does not identify arbitrary custom encoding logic. [Checksum definition and algorithms](https://github.com/root-project/root/blob/v6-40-04/core/meta/src/TClass.cxx#L6631-L6750).

An object has a class identity from its enclosing context or ROOT class/object-tag machinery; that identity is distinct from the class version read by the class's streamer. The generic object reader obtains the class and invokes its streaming behavior. Embedded value objects need not each repeat a class-name tag when the enclosing member schema already establishes their type. [Generic object/class reader](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L2519-L2640), [class tags](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L2738-L2822).

## Objectwise headers

For `WriteVersion`, an explicitly versioned ordinary class normally writes its short version number; its schema checksum is not repeated in every such object header. When the class is foreign and its version is at most one, this path writes version zero followed by its checksum instead. Byte counts are optional to `WriteVersion`; `ReadVersion` accommodates older records without a leading count. A handwritten streamer is executable logic and is not compelled to use this standard envelope. [Exact header writer](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L3153-L3176), [header reader](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L2933-L3033).

The zero-version read path is conditional: legacy class-version-zero cases can lack a checksum, while foreign zero-version cases can carry one. Old unversioned version-one records can require file-level StreamerInfo lookup. A generic rule that every zero means either “no payload” or “checksum follows” is therefore not justified without the class/envelope context. `ReadClassBuffer` also explicitly accounts for version-zero objects lacking StreamerInfo. These are historical constraints, not an expanded first-release guarantee. [Conditional zero/one handling](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L2966-L3033), [missing version-zero metadata](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L3488-L3517).

The ordinary automatic class-buffer writer emits a version/count envelope, records usage of its StreamerInfo, runs objectwise actions, and closes the count. That sequence establishes the metadata-driven encoding when the producer actually uses it; finding an independently stored StreamerInfo does not establish that this sequence was used for every object of that class. [WriteClassBuffer](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L3691-L3728).

## Memberwise and split transport

| Transport | Available version/schema selection evidence | What must not be inferred |
| --- | --- | --- |
| Ordinary objectwise automatic class buffer | Class from context; object header version or contextual checksum form; file StreamerInfo | A checksum in every object header |
| Memberwise STL object collection | Collection envelope carries memberwise flag; current route writes one element version/checksum selector before count and member values | A complete object header for every collection element |
| Unsplit bypass-enabled TClonesArray | Array header contains `classname;version`; array status selects bypass; ReadClones selects that element StreamerInfo | A per-element version/count envelope or separate payload checksum |
| Split class/collection members | Branch metadata contains class/version/checksum and streamer-element IDs; count/member branches supply values | A class envelope on every primitive/member branch value, or a complete class hierarchy recoverable from branch names |

STL memberwise transport places `kStreamedMemberWise` in the collection envelope's version word; the read path tests it and masks it out before interpreting the underlying version. Its current element selector is read with `ReadVersionForMemberWise` without a byte count. Missing element StreamerInfo can be tolerated by ROOT when a collection is always empty; this is not evidence that nonempty values can be decoded without a schema. [Memberwise envelope](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L3183-L3208), [flag test](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfoActions.cxx#L1157-L1167), [flag mask and element selector](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfoActions.cxx#L772-L797), [element write selector](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfoActions.cxx#L1049-L1074), [memberwise-version reader](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L3080-L3145).

TClonesArray's bypass route records a textual class/version selector and obtains the memberwise actions from that contained class/version. Split collection member branches instead obtain an action sequence from branch/streamer metadata. [Array selector and transport](https://github.com/root-project/root/blob/v6-40-04/core/cont/src/TClonesArray.cxx#L754-L907), [ReadClones version selection](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferIO.cxx#L368-L393), [split count/member reading](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBranchElement.cxx#L4513-L4582).

`TBranchElement` records `fClassVersion` and `fCheckSum` from the applicable class/StreamerInfo during construction. It uses those to obtain the branch interpretation and has checksum-search paths for foreign/unloaded version-one schemas. Its source explicitly leaves a FIXME about checking a found schema against a branch checksum; froot's policy need not duplicate that unchecked behavior. [Recorded identifiers](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBranchElement.cxx#L208-L220), [branch interpretation lookup](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBranchElement.cxx#L2199-L2235).

## Nested objects and bases have their own selection context

Objectwise nested value objects and ordinary bases are dispatched through their own class buffer or their own custom streamer. `ReadClassBuffer` reads the nested envelope before selecting its schema; the containing object's version is not substituted for the nested/base version. Custom base streamers remain executable alternatives to this route. [Objectwise class-buffer action](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfoActions.cxx#L330-L340), [nested header read](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TBufferFile.cxx#L3548-L3558), [base custom/automatic routes](https://github.com/root-project/root/blob/v6-40-04/core/meta/src/TStreamerElement.cxx#L813-L842).

For memberwise bases, `TStreamerBase` records the base version and checksum used to select base actions. Its current version-three representation explicitly stores `fBaseVersion`. `fBaseCheckSum` is a reference alias into the inherited `fMaxIndex[1]` storage; it is not an independent serialized checksum field. Older representations can infer a base version from the available class. Memberwise actions can inline the chosen base action sequence rather than reading an objectwise base header for each element. [Base metadata construction/selection](https://github.com/root-project/root/blob/v6-40-04/core/meta/src/TStreamerElement.cxx#L658-L682), [base schema lookup](https://github.com/root-project/root/blob/v6-40-04/core/meta/src/TStreamerElement.cxx#L749-L766), [base metadata version read](https://github.com/root-project/root/blob/v6-40-04/core/meta/src/TStreamerElement.cxx#L851-L880), [inherited max-index serialization](https://github.com/root-project/root/blob/v6-40-04/core/meta/src/TStreamerElement.cxx#L541-L565), [memberwise base subsequence](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfoActions.cxx#L3710-L3720).

Split collection unrolling may omit base-class nodes from the branch hierarchy. Source schema identities, base/member descriptions, and element links therefore matter alongside branch descriptors. [Base elision](https://github.com/root-project/root/blob/v6-40-04/tree/tree/src/TBranchElement.cxx#L6325-L6344).

## Ambiguity is real

ROOT explicitly states that on-file StreamerInfo cannot distinguish an explicitly specified version one from an unversioned schema whose on-file version is one. It can use checksums to distinguish those layouts and assign runtime slots differing from the original on-file version. Preserve the distinction between observed on-file identifiers and a library's resolved schema identity. [BuildCheck ambiguity and reconciliation](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfo.cxx#L1037-L1124).

The same class name/version can have differing checksums, for example when a producer changed members without incrementing its version. ROOT compares metadata, handles legacy checksum variants, and emits explicit warnings about conflicting schemas and incompatible writes. Version alone is not a universal schema key; a checksum mismatch also is not always a new incompatible schema because historical checksum algorithms changed. [Conflict handling](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfo.cxx#L1133-L1163), [same-version conflict warnings](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfo.cxx#L1267-L1294), [current-class conflict](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfo.cxx#L1367-L1384).

On-file StreamerInfo alone cannot reliably prove that arbitrary objectwise payloads used automatic rather than handwritten serialization. The metadata stores schema descriptions, not the streamer function body. Runtime `TClass` maintains custom streamer function pointers and a transient custom-member classification; the direct-StreamerInfo-use test compares a runtime implementation pointer. These facts can guide producer/runtime behavior, but are not a universal persisted proof available to a pure file reader. Some element kinds do explicitly require specialized streaming; their presence is useful evidence, while their absence is insufficient to certify arbitrary custom code. This conclusion is an inference from the serialized fields and dispatch source, not a claim that ROOT exposes no useful encoding metadata. [Persisted schema fields](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfo.cxx#L5608-L5711), [runtime custom-function classification](https://github.com/root-project/root/blob/v6-40-04/core/meta/inc/TClass.h#L247-L262), [direct-use test](https://github.com/root-project/root/blob/v6-40-04/core/meta/inc/TClass.h#L422), [specialized element actions](https://github.com/root-project/root/blob/v6-40-04/io/io/src/TStreamerInfoActions.cxx#L4671-L4689).

Inference: a custom producer can change executable byte-encoding logic while leaving declared member schema and version unchanged. Matching class/version/checksum therefore establishes neither arbitrary streamer semantics nor an unambiguous codec in that situation. Byte-count completion validates framing, not that decoded field meanings match an unknown producer's code. Registry ambiguity and metadata-fallback behavior remain human design choices.

## Current vector and user-class corpus implications

The exact headers declare **TLorentzVector 4** and **TVector3 3**. Both have handwritten `Streamer` functions that route their current versions to `ReadClassBuffer` and write via `WriteClassBuffer`. TLorentzVector versions at most three and TVector3 versions at most two instead have explicit historical reads with differing `TObject` handling. Thus “class has custom Streamer” is not equivalent to “current payload uses non-metadata bytes”; dispatch is version and transport dependent. A current TLorentzVector also requires interpreting its nested TVector3/base representations, whose versions are independent. [TLorentzVector version](https://github.com/root-project/root/blob/v6-40-04/math/physics/inc/TLorentzVector.h#L265), [TLorentzVector streamer](https://github.com/root-project/root/blob/v6-40-04/math/physics/src/TLorentzVector.cxx#L298-L319), [TVector3 version](https://github.com/root-project/root/blob/v6-40-04/math/physics/inc/TVector3.h#L191), [TVector3 streamer](https://github.com/root-project/root/blob/v6-40-04/math/physics/src/TVector3.cxx#L418-L437).

Representative future corpus evidence should independently cover an automatically streamed user class with inherited/nested values, a genuinely custom-encoded user class requiring declared codec knowledge, current built-in vector versions, and actual admitted objectwise/memberwise/split transports. Conflict cases can separately establish same-version/different-schema behavior and schema-checksum availability. Producer source/dictionary selection belongs in the fixture manifest because the file cannot universally supply the missing custom-function semantics. These are evidence requirements implied by the facts, not a selected dispatch policy or expanded historical compatibility promise.

## Compile-only evidence for illustrative factory/plan traits

On 2026-10-11, `/tmp/froot_codec_plan_probe.rs` compiled successfully with the pinned shell's `rustc 1.98.1 (48a229cea 2026-09-01)`, edition 2024. Names and payload operations in the probe are illustrative, not selected froot API definitions. It checks separate trait-object-compatible `DecoderFactory`/`DecodePlan` and `EncoderFactory`/`EncodePlan` pairs:

```rust
trait DecodePlan {
    fn output_schema(&self) -> &Schema;
    fn dependencies(&self) -> &Dependencies;
    fn decode(&self, input: &mut DecodeInput<'_>, output: &mut ArrayBuilder) -> Result<()>;
}
trait DecoderFactory {
    fn prepare(&self, request: &DecodeRequest<'_>) -> Result<Box<dyn DecodePlan>>;
}
trait EncodePlan {
    fn input_schema(&self) -> &Schema;
    fn target(&self) -> &EncodeTarget;
    fn dependencies(&self) -> &Dependencies;
    fn encode(
        &self,
        input: &ArrayView<'_>,
        context: &mut EncodeContext,
        output: &mut PayloadWriter<'_>,
    ) -> Result<()>;
}
trait EncoderFactory {
    fn prepare(&self, request: &EncodeRequest<'_>) -> Result<Box<dyn EncodePlan>>;
}
```

Factories were invoked through `&dyn` factory objects and returned boxed plans. Plans were invoked through `&dyn` plan objects, including successive calls with distinct temporary input/output borrow lifetimes. Borrowed method parameters do not require GATs here: the methods return a lifetime-independent result rather than a borrow-dependent associated output. The schema/dependency accessors borrow their plan-owned metadata. The encoder also exposes its target declaration and dependencies: the illustrative `EncodeTarget` owns its target class name, class version, and schema declaration; `target` and `dependencies` were called through `&dyn EncodePlan` in the recompiled positive probe. The decoder plan contains an `Rc` marker and still compiles, demonstrating that these trait definitions impose no `Send`/`Sync` supertrait requirement.

The positive probe returns prepared plans after local preparation requests and their locally owned schema/dependency inputs have gone out of scope. Its plan retains owned copies; other appropriately owned retention strategies are possible. The returned `Box<dyn Plan>` has the ordinary default `'static` object lifetime bound in these signatures: it cannot retain a non-static request borrow. This bound does not mean the allocation must live forever.

`/tmp/froot_codec_plan_bad_probe.rs` intentionally attempted to return a decoder plan retaining references into the borrowed request. Compilation failed as expected because the request's lifetime would need to outlive `'static`. Returning an explicitly request-borrowing trait object would be a different contract; it is not forced by borrowed parameters in `decode` or `encode`.

The command was run from `/tmp`:

```sh
rtk proxy direnv exec /home/dene/research/froot rustc --edition=2024 /tmp/froot_codec_plan_probe.rs -o /tmp/froot_codec_plan_probe
```

These functions were not executed. This proves dyn compatibility and lifetime feasibility of the shape, not reusable-plan correctness, immutable state, concurrency guarantees, checked cursors, bounded builders, byte-count accounting, transactional output, or codec semantics. An `&self` method alone does not guarantee those properties; user-supplied implementations and their surrounding contracts still matter. No production or design files were changed for this probe.
