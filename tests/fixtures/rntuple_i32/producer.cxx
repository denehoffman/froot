#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TFile.h>

#include <cstdint>
#include <iostream>
#include <limits>
#include <stdexcept>
#include <string>

void require(bool condition)
{
   if (!condition)
      throw std::runtime_error("unexpected ROOT i32 page fixture");
}

std::int32_t value(std::int32_t entry)
{
   if (entry % 17 == 0)
      return std::numeric_limits<std::int32_t>::min();
   if (entry % 19 == 0)
      return std::numeric_limits<std::int32_t>::max();
   return entry * 101 - 9010;
}

void generate(const char *path, bool checksummed)
{
   TFile file((std::string(path) + "?reproducible=i32.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto event = model->MakeField<std::int32_t>("event");
   auto other = model->MakeField<std::int32_t>("other");
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(128);
   options.SetMaxUnzippedPageSize(128);
   options.SetEnablePageChecksums(checksummed);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (std::int32_t entry = 0; entry < 2141; ++entry) {
      *event = value(entry);
      *other = entry + 5;
      writer->Fill();
      if (entry == 36 || entry == 89)
         writer->CommitCluster(entry == 89);
   }
   writer.reset();
}

void inspect(const char *path, bool checksummed)
{
   auto reader = ROOT::RNTupleReader::Open("events", path);
   require(reader->GetNEntries() == 2141);
   auto event = reader->GetView<std::int32_t>("event");
   auto other = reader->GetView<std::int32_t>("other");
   for (auto entry : reader->GetEntryRange())
      require(event(entry) == value(entry) && other(entry) == entry + 5);
   const auto &desc = reader->GetDescriptor();
   require(desc.GetNClusterGroups() == 2 && desc.GetNClusters() == 3 && desc.GetNPhysicalColumns() == 2);
   for (const auto &cluster : desc.GetClusterIterable()) {
      for (unsigned column = 0; column != 2; ++column) {
         auto entry = cluster.GetFirstEntryIndex();
         require(cluster.GetColumnRange(column).GetFirstElementIndex() == entry);
         const auto &pages = cluster.GetPageRange(column).GetPageInfos();
         require(pages.size() >= 2);
         for (const auto &page : pages) {
            require(page.HasChecksum() == checksummed && page.GetNElements() <= 32 &&
                    page.GetLocator().GetNBytesOnStorage() == 4 * page.GetNElements());
            std::cout << cluster.GetId() << ' ' << column << ' ' << entry << ' ' << page.GetNElements() << ' '
                      << page.GetLocator().GetPosition<std::uint64_t>() << ' '
                      << page.GetLocator().GetNBytesOnStorage() << ' ' << page.HasChecksum() << '\n';
            entry += page.GetNElements();
         }
         require(entry == cluster.GetFirstEntryIndex() + cluster.GetNEntries());
      }
   }
}

int main(int argc, char **argv)
{
   require(argc == 4);
   const bool checksummed = std::string(argv[3]) == "checksummed";
   if (std::string(argv[1]) == "generate")
      generate(argv[2], checksummed);
   else
      inspect(argv[2], checksummed);
}
