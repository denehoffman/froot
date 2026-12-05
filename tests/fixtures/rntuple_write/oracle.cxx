#include <ROOT/RNTuple.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <TFile.h>
#include <TKey.h>

#include <array>
#include <cstdint>
#include <iostream>
#include <limits>
#include <stdexcept>
#include <string>

void require(bool condition)
{
   if (!condition)
      throw std::runtime_error("unexpected froot RNTuple output");
}

int main(int argc, char **argv)
{
   require(argc == 3);
   const bool empty = std::string(argv[2]) == "empty";
   const std::array<std::int32_t, 9> values = {std::numeric_limits<std::int32_t>::min(), -33, -1, 0, 99,
                                                std::numeric_limits<std::int32_t>::max(), 18, -9, 42};
   TFile file(argv[1]);
   require(!file.IsZombie() && file.GetNkeys() == 1);
   const auto *key = file.GetKey("events");
   require(key && std::string(key->GetClassName()) == "ROOT::RNTuple");
   const auto *anchor = file.Get<ROOT::RNTuple>("events");
   require(anchor && anchor->GetVersionEpoch() == 1 && anchor->GetVersionMajor() == 0 &&
           anchor->GetVersionMinor() == 2 && anchor->GetVersionPatch() == 0 &&
           anchor->GetLenHeader() == anchor->GetNBytesHeader() && anchor->GetLenFooter() == anchor->GetNBytesFooter());

   auto reader = ROOT::RNTupleReader::Open("events", argv[1]);
   require(reader->GetNEntries() == (empty ? 0 : values.size()));
   auto field = reader->GetView<std::int32_t>("value");
   for (auto entry : reader->GetEntryRange())
      require(field(entry) == values.at(entry));
   const auto &desc = reader->GetDescriptor();
   require(desc.GetNFields() == 2 && desc.GetNPhysicalColumns() == 1);
   require(desc.GetNClusterGroups() == (empty ? 0 : 2) && desc.GetNClusters() == (empty ? 0 : 2));
   const auto &logical = desc.GetFieldDescriptor(0);
   const auto &column = desc.GetColumnDescriptor(0);
   require(logical.GetFieldName() == "value" && logical.GetTypeName() == "std::int32_t" &&
           column.GetFieldId() == 0 && column.GetPhysicalId() == 0 &&
           column.GetType() == ROOT::ENTupleColumnType::kInt32 && column.GetBitsOnStorage() == 32);
   std::cout << "entries " << reader->GetNEntries() << '\n';
   std::cout << "field value std::int32_t Int32 32\n";
   for (const auto &cluster : desc.GetClusterIterable()) {
      const auto clusterId = cluster.GetId();
      require(clusterId < 2 && cluster.GetFirstEntryIndex() == (clusterId == 0 ? 0 : 4) &&
              cluster.GetNEntries() == (clusterId == 0 ? 4 : 5));
      const auto &range = cluster.GetColumnRange(0);
      require(range.GetFirstElementIndex() == cluster.GetFirstEntryIndex() && range.GetCompressionSettings() == 0);
      const auto &pages = cluster.GetPageRange(0).GetPageInfos();
      require(pages.size() == 2 && pages[0].GetNElements() == 3 && pages[1].GetNElements() == clusterId + 1);
      for (const auto &page : pages) {
         require(page.HasChecksum() && page.GetNElements() * 4 == page.GetLocator().GetNBytesOnStorage());
         std::cout << "page " << clusterId << ' ' << page.GetNElements() << ' '
                   << page.GetLocator().GetPosition<std::uint64_t>() << ' '
                   << page.GetLocator().GetNBytesOnStorage() << '\n';
      }
   }
}
