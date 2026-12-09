#include <ROOT/RNTuple.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TFile.h>

#include <cstdint>
#include <iostream>
#include <source_location>
#include <stdexcept>
#include <string>

constexpr unsigned entries = 769;

void require(bool condition, std::source_location where = std::source_location::current())
{
   if (!condition)
      throw std::runtime_error("unexpected RNTuple codec fixture at line " + std::to_string(where.line()));
}

void generate(const char *path, int settings)
{
   TFile file((std::string(path) + "?reproducible=rntuple-codecs.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   model->SetDescription(std::string(2048, 'x'));
   auto value = model->MakeField<std::int32_t>("value");
   auto other = model->MakeField<std::int32_t>("other");
   using Type = ROOT::ENTupleColumnType;
   model->GetMutableField("value").SetColumnRepresentatives({{Type::kInt32}});
   model->GetMutableField("other").SetColumnRepresentatives({{Type::kInt32}});
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(settings);
   options.SetInitialUnzippedPageSize(256);
   options.SetMaxUnzippedPageSize(256);
   options.SetEnablePageChecksums(true);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (unsigned entry = 0; entry < entries; ++entry) {
      *value = 51 - static_cast<std::int32_t>(entry / 16);
      *other = entry % 13;
      writer->Fill();
      if (entry == 255 || entry == 511)
         writer->CommitCluster(true);
   }
}

void inspect(const char *path, int settings)
{
   TFile file(path);
   require(!file.IsZombie());
   const auto *anchor = file.Get<ROOT::RNTuple>("events");
   require(anchor != nullptr);
   std::cout << "header " << anchor->GetSeekHeader() << ' ' << anchor->GetNBytesHeader()
             << ' ' << anchor->GetLenHeader() << '\n';
   std::cout << "footer " << anchor->GetSeekFooter() << ' ' << anchor->GetNBytesFooter()
             << ' ' << anchor->GetLenFooter() << '\n';
   auto reader = ROOT::RNTupleReader::Open("events", path);
   require(reader->GetNEntries() == entries);
   auto value = reader->GetView<std::int32_t>("value");
   auto other = reader->GetView<std::int32_t>("other");
   for (auto entry : reader->GetEntryRange()) {
      require(value(entry) == 51 - static_cast<std::int32_t>(entry / 16));
      require(other(entry) == static_cast<std::int32_t>(entry % 13));
   }

   const auto &desc = reader->GetDescriptor();
   require(desc.GetNPhysicalColumns() == 2 && desc.GetNClusters() == 3);
   for (const auto &group : desc.GetClusterGroupIterable()) {
      const auto locator = group.GetPageListLocator();
      std::cout << "list " << locator.GetPosition<std::uint64_t>() << ' '
                << locator.GetNBytesOnStorage() << ' ' << group.GetPageListLength() << '\n';
   }
   for (const auto &cluster : desc.GetClusterIterable()) {
      for (unsigned column = 0; column < 2; ++column) {
         const auto &range = cluster.GetColumnRange(column);
         require(range.GetCompressionSettings() == static_cast<unsigned>(settings));
         auto first = range.GetFirstElementIndex();
         for (const auto &page : cluster.GetPageRange(column).GetPageInfos()) {
            require(page.HasChecksum());
            const auto &locator = page.GetLocator();
            std::cout << "page " << column << ' ' << first << ' ' << page.GetNElements() << ' '
                      << locator.GetPosition<std::uint64_t>() << ' ' << locator.GetNBytesOnStorage() << '\n';
            first += page.GetNElements();
         }
      }
   }
}

int main(int argc, char **argv)
{
   require(argc == 4);
   const auto settings = std::stoi(argv[3]);
   if (std::string(argv[1]) == "generate")
      generate(argv[2], settings);
   else
      inspect(argv[2], settings);
}
