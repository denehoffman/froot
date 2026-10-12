# froot

The domain of reading and writing CERN ROOT files and their stored data.

## Language

**ROOT file**:
A file in CERN ROOT's persistent data format, containing stored data and metadata.

**Event**:
A logical record in an event dataset, such as one entry in a ROOT tree.
_Avoid_: Particle collision, when referring to a stored record rather than its physical meaning.

**Event batch**:
A group of events exposed together for processing.
_Avoid_: Basket, when referring to the group presented to a caller rather than a storage unit.

**Projection**:
The logical dataset fields selected for a read. Their stored representations
may require additional structural data to interpret.
_Avoid_: Branch filter, when referring to selection of logical object members.

**TTree**:
ROOT's tree-based dataset format, storing entries across branches.

**Basket**:
A TTree storage unit containing a branch's serialized entry data and the
information needed to locate its entries.
_Avoid_: Event batch, when referring to the physical storage unit.

**TTree cluster**:
A contiguous range of TTree entries used to group branch storage for I/O.
It does not imply exactly one basket per branch.

**TClonesArray**:
A ROOT collection with indexed slots containing objects of one `TObject`-derived
class. Slots may be empty.

**RNTuple**:
ROOT's newer columnar dataset format, with its own schema and storage layout.
_Avoid_: RDataFrame, when naming a stored dataset format.

**RNTuple page**:
A storage unit containing values from one physical RNTuple column.
_Avoid_: Event batch, when referring to the physical storage unit.

**RNTuple cluster**:
A group of RNTuple column data covering a contiguous range of dataset entries.
Child collections have their own element counts within the cluster.

**Attribute set**:
A named collection of user data associated with ranges of RNTuple entries,
with its own schema.

**RDataFrame**:
ROOT's high-level data-analysis interface, which can process datasets and write
TTree or RNTuple output.

**Streamer**:
Serialization and deserialization logic for the persisted representation of a
ROOT class, including any class-version-specific behavior.

**StreamerInfo**:
ROOT metadata describing a class's persistent schema. It need not fully
describe the bytes handled by a custom streamer.

**Class version**:
The ROOT version identifier for a class's persistent representation.
_Avoid_: ROOT release, when referring to the version of an individual class.

**Source schema**:
A description of the persistent members and bases of a stored ROOT class,
with its class identity and available version/checksum information.

**Schema checksum**:
A ROOT identifier computed from a class's persistent schema. It is distinct
from the class version and from a checksum of the serialized payload.

**UserInfo**:
The list of user objects associated with a TTree.
_Avoid_: File metadata, when referring specifically to this tree-owned list.

**Named object**:
An object stored under a name in a ROOT file or directory, such as a dataset
or an object containing associated metadata.

**Key cycle**:
A ROOT key's cycle number, distinguishing stored occurrences of the same key
name within a directory. It is distinct from the payload class version.

**Finalization**:
Completion of a ROOT file's data and indexing/type metadata for ordinary readback.
