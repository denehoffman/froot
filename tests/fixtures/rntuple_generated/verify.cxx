#include <ROOT/RColumn.hxx>
#include <ROOT/RNTupleAttrReading.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RPageStorage.hxx>
#include <TFile.h>
#include <TVector3.h>

#include <algorithm>
#include <array>
#include <bit>
#include <cstdint>
#include <fstream>
#include <stdexcept>
#include <string_view>
#include <variant>
#include <vector>

namespace {
using Choice = std::variant<std::int32_t, double>;
using Samples = std::vector<std::array<std::int32_t, 2>>;

void require(bool ok, const char *context)
{
   if (!ok)
      throw std::runtime_error(context);
}

void verify(const char *path, const char *expectedPath, std::string_view profile)
{
   require(profile == "raw" || profile == "zlib", "unknown output profile");
   const bool zlib = profile == "zlib";
   std::ifstream expected(expectedPath);
   unsigned rows = 0, attributes = 0;
   require(bool(expected >> rows >> attributes), "missing generated row counts");
   require(rows <= 28 && attributes <= 10, "generated row counts exceed corpus bounds");
   TFile file(path, "READ");
   require(!file.IsZombie() && !file.TestBit(TFile::kRecovered), "incomplete generated file");
   require(file.GetListOfKeys()->GetSize() == 2 && file.GetKey("events") && file.GetKey("streamed"),
           "incorrect keys or visible linked sets");

   auto events = ROOT::RNTupleReader::Open("events", path);
   auto streamed = ROOT::RNTupleReader::Open("streamed", path);
   require(events->GetNEntries() == rows && streamed->GetNEntries() == rows, "incorrect row counts");
   auto ids = events->GetView<std::int32_t>("id");
   auto samples = events->GetView<Samples>("samples");
   auto choices = events->GetView<Choice>("choice");
   const auto &streamDescriptor = streamed->GetDescriptor();
   const auto positionId = streamDescriptor.FindFieldId("position");
   const auto &positionField = streamDescriptor.GetFieldDescriptor(positionId);
   require(positionField.GetStructure() == ROOT::ENTupleStructure::kStreamer &&
           positionField.GetTypeName() == "TVector3" && positionField.GetTypeVersion() == 3 &&
           positionField.GetTypeChecksum() == 2880880158u, "incorrect streamed field declaration");
   const auto payload = streamDescriptor.FindPhysicalColumnId(positionId, 1, 0);
   require(streamDescriptor.GetColumnDescriptor(payload).GetType() == ROOT::ENTupleColumnType::kByte,
           "incorrect streamed payload column");
   std::ifstream storedFile(path, std::ios::binary);
   bool compressed = false;
   for (const auto &cluster : streamDescriptor.GetClusterIterable()) {
      require(cluster.GetColumnRange(payload).GetCompressionSettings() == (zlib ? 104 : 0),
              "incorrect streamed page compression settings");
      for (const auto &page : cluster.GetPageRange(payload).GetPageInfos()) {
         const auto &locator = page.GetLocator();
         const auto stored = locator.GetNBytesOnStorage();
         require(page.HasChecksum() && stored <= page.GetNElements(), "incorrect streamed page extent");
         if (stored < page.GetNElements()) {
            char tag[2]{};
            storedFile.seekg(locator.GetPosition<std::uint64_t>());
            storedFile.read(tag, sizeof tag);
            require(zlib && storedFile.good() && std::string_view(tag, sizeof tag) == "ZL",
                    "incorrect stored compression block");
            compressed = true;
         }
      }
   }
   require(!zlib || rows == 0 || compressed, "nonempty zlib output has no compressed streamed page");

   // Inspect the switch independently. A valueless row has a zero tag and
   // index, so the oracle only materializes the nonzero C++ alternatives.
   auto source = ROOT::Internal::RPageSource::Create("events", path);
   source->Attach();
   const auto descriptor = source->GetSharedDescriptorGuard()->Clone();
   using ROOT::Internal::RColumn;
   using ROOT::Internal::RColumnSwitch;
   const auto switchId = descriptor.FindPhysicalColumnId(descriptor.FindFieldId("choice"), 0, 0);
   const auto &switchDescriptor = descriptor.GetColumnDescriptor(switchId);
   require(switchDescriptor.GetType() == ROOT::ENTupleColumnType::kSwitch, "incorrect variant switch");
   auto switches = RColumn::Create<RColumnSwitch>(switchDescriptor.GetType(), switchDescriptor.GetIndex(), 0);
   switches->ConnectPageSource(switchDescriptor.GetFieldId(), *source);

   std::vector<ROOT::DescriptorId_t> clusters;
   for (const auto &cluster : descriptor.GetClusterIterable())
      clusters.push_back(cluster.GetId());
   std::sort(clusters.begin(), clusters.end(), [&](auto left, auto right) {
      return descriptor.GetClusterDescriptor(left).GetFirstEntryIndex() <
             descriptor.GetClusterDescriptor(right).GetFirstEntryIndex();
   });
   unsigned observedRows = 0;
   for (const auto id : clusters) {
      const auto &cluster = descriptor.GetClusterDescriptor(id);
      std::array<unsigned, 2> caseCounts{};
      for (unsigned local = 0; local < cluster.GetNEntries(); ++local) {
         const auto row = cluster.GetFirstEntryIndex() + local;
         require(row == observedRows++, "incorrect cluster entry order");
         std::int32_t id = 0;
         unsigned tag = 0, producerEntry = 0, count = 0;
         std::uint64_t bits = 0;
         require(bool(expected >> id >> tag >> bits >> producerEntry >> count), "missing generated row");
         require(tag <= 2 && producerEntry < 13 && count <= 5, "unexpected generated row coordinates");
         require(ids(row) == id, "incorrect scalar");
         const auto &stored = samples(row);
         require(stored.size() == count, "incorrect collection size");
         for (const auto &sample : stored) {
            std::array<std::int32_t, 2> value{};
            require(bool(expected >> value[0] >> value[1]) && sample == value, "incorrect fixed array");
         }
         RColumnSwitch value{};
         switches->Read(ROOT::RNTupleLocalIndex(cluster.GetId(), local), &value);
         require(value.GetTag() == tag, "incorrect variant tag");
         require(value.GetIndex() == (tag == 0 ? 0 : caseCounts[tag - 1]++), "incorrect variant case coordinate");
         if (tag == 1)
            require(static_cast<std::uint32_t>(std::get<std::int32_t>(choices(row))) == bits, "incorrect variant int");
         if (tag == 2)
            require(std::bit_cast<std::uint64_t>(std::get<double>(choices(row))) == bits, "incorrect variant real");

         streamed->LoadEntry(row);
         const auto &position = *streamed->GetModel().GetDefaultEntry().GetPtr<TVector3>("position");
         const double entry = producerEntry;
         const unsigned storedBit = 1U << 20;
         const unsigned persisted = ~unsigned(TObject::kIsOnHeap | TObject::kNotDeleted);
         require(position.X() == -entry - 0.5 && position.Y() == entry + 0.25 &&
                 position.Z() == -3.0 * entry - 0.125 && position.GetUniqueID() == 300 + producerEntry &&
                 position.TestBits(persisted) == (producerEntry % 2 == 0 ? 0 : storedBit), "incorrect streamed TVector3");
      }
   }
   require(observedRows == rows, "incorrect cluster entry coverage");

   require(events->GetDescriptor().GetNAttributeSets() == 2, "incorrect number of linked attributes");
   auto empty = events->OpenAttributeSet("empty");
   auto quality = events->OpenAttributeSet("quality");
   require(empty->GetNEntries() == 0 && quality->GetNEntries() == attributes, "incorrect attribute row count");
   auto attr = quality->CreateEntry();
   const auto code = attr->GetPtr<std::int32_t>("code");
   for (unsigned row = 0; row < attributes; ++row) {
      std::uint64_t start = 0, end = 0;
      std::int32_t expectedCode = 0;
      require(bool(expected >> start >> end >> expectedCode), "missing expected attribute");
      const auto range = quality->LoadEntry(row, *attr);
      require(range.GetStart() == start && range.GetLength() == end - start && *code == expectedCode,
              "incorrect linked attribute");
   }
   expected >> std::ws;
   require(expected.eof(), "unread expected values");
}
} // namespace

int main(int argc, char **argv)
{
   if (argc != 4)
      return 2;
   verify(argv[1], argv[2], argv[3]);
}
