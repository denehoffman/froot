#include <ROOT/RNTuple.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <TFile.h>
#include <TKey.h>

#include <array>
#include <cstdint>
#include <fstream>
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
   const std::string profile = argv[2];
   const bool empty = profile == "empty";
   const bool multiblock = profile == "zlib-multiblock";
   const bool zlib = profile == "zlib" || multiblock;
   const std::array<std::int32_t, 9> values = {std::numeric_limits<std::int32_t>::min(), -33, -1, 0, 99,
                                                std::numeric_limits<std::int32_t>::max(), 18, -9, 42};
   const std::array<std::int32_t, 4> tail = {values[0], values[1], values[4], values[5]};
   const auto compressedElements = multiblock ? 32'767 : 256;
   const auto remainingElements = multiblock ? 16'384 : tail.size();
   TFile file(argv[1]);
   require(!file.IsZombie() && file.GetNkeys() == 1);
   const auto *key = file.GetKey("events");
   require(key && std::string(key->GetClassName()) == "ROOT::RNTuple");
   const auto *anchor = file.Get<ROOT::RNTuple>("events");
   require(anchor && anchor->GetVersionEpoch() == 1 && anchor->GetVersionMajor() == 0 &&
           anchor->GetVersionMinor() == 2 && anchor->GetVersionPatch() == 0 &&
           anchor->GetLenHeader() == anchor->GetNBytesHeader() && anchor->GetLenFooter() == anchor->GetNBytesFooter());

   auto reader = ROOT::RNTupleReader::Open("events", argv[1]);
   const auto entries = empty ? 0 : zlib ? compressedElements + remainingElements : values.size();
   require(reader->GetNEntries() == entries);
   auto field = reader->GetView<std::int32_t>("value");
   for (auto entry : reader->GetEntryRange()) {
      if (zlib)
         require(field(entry) == (multiblock || entry < compressedElements ? 17 : tail.at(entry - compressedElements)));
      else
         require(field(entry) == values.at(entry));
   }
   const auto &desc = reader->GetDescriptor();
   require(desc.GetNFields() == 2 && desc.GetNPhysicalColumns() == 1);
   const unsigned groups = empty ? 0 : zlib ? 1 : 2;
   require(desc.GetNClusterGroups() == groups && desc.GetNClusters() == groups);
   const auto &logical = desc.GetFieldDescriptor(0);
   const auto &column = desc.GetColumnDescriptor(0);
   require(logical.GetFieldName() == "value" && logical.GetTypeName() == "std::int32_t" &&
           column.GetFieldId() == 0 && column.GetPhysicalId() == 0 &&
           column.GetType() == ROOT::ENTupleColumnType::kInt32 && column.GetBitsOnStorage() == 32);
   std::cout << "entries " << reader->GetNEntries() << '\n';
   std::cout << "field value std::int32_t Int32 32\n";
   for (const auto &cluster : desc.GetClusterIterable()) {
      const auto clusterId = cluster.GetId();
      require(clusterId < groups && cluster.GetFirstEntryIndex() == (clusterId == 0 ? 0 : 4) &&
              cluster.GetNEntries() == (zlib ? entries : clusterId == 0 ? 4 : 5));
      const auto &range = cluster.GetColumnRange(0);
      require(range.GetFirstElementIndex() == cluster.GetFirstEntryIndex() &&
              range.GetCompressionSettings() == (zlib ? 104 : 0));
      const auto &pages = cluster.GetPageRange(0).GetPageInfos();
      require(pages.size() == 2 && pages[0].GetNElements() == (zlib ? compressedElements : 3) &&
              pages[1].GetNElements() == (zlib ? remainingElements : clusterId + 1));
      for (const auto &page : pages) {
         const auto &locator = page.GetLocator();
         const auto stored = locator.GetNBytesOnStorage();
         require(page.HasChecksum());
         if (zlib && (multiblock || page.GetNElements() == compressedElements)) {
            require(stored < page.GetNElements() * 4);
            std::ifstream input(argv[1], std::ios::binary);
            unsigned blocks = 0;
            for (std::uint64_t offset = 0; offset < stored; ++blocks) {
               std::array<unsigned char, 9> header{};
               input.seekg(locator.GetPosition<std::uint64_t>() + offset);
               input.read(reinterpret_cast<char *>(header.data()), header.size());
               require(input.good() && header[0] == 'Z' && header[1] == 'L');
               auto size = [&](unsigned index) {
                  return header[index] | (unsigned(header[index + 1]) << 8) | (unsigned(header[index + 2]) << 16);
               };
               const auto framed = header.size() + size(3);
               require(framed < size(6) && offset + framed <= stored);
               offset += framed;
            }
            require(blocks == (multiblock && page.GetNElements() == compressedElements ? 2u : 1u));
         } else {
            require(page.GetNElements() * 4 == stored);
         }
         std::cout << "page " << clusterId << ' ' << page.GetNElements() << ' '
                   << locator.GetPosition<std::uint64_t>() << ' ' << stored << '\n';
      }
   }
}
