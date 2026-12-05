#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TFile.h>

#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <string>

constexpr unsigned entries = 15;

std::string value(unsigned entry)
{
   if (entry >= 5 && entry < 10)
      return {};
   switch (entry % 5) {
   case 0: return {};
   case 1: return "plain";
   case 2: return std::string{'x', '\0', 'y'};
   case 3: return std::string{char(0xff), '\0', char(0x80), 'z'};
   default:
      std::string out;
      for (unsigned i = 0; i < 101; ++i)
         out.push_back(char((i * 73 + entry) & 0xff));
      return out;
   }
}

void require(bool condition)
{
   if (!condition)
      throw std::runtime_error("unexpected RNTuple string fixture");
}

void generate(const char *path, bool index32)
{
   TFile file((std::string(path) + "?reproducible=strings.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto text = model->MakeField<std::string>("value");
   auto number = model->MakeField<std::int32_t>("entry");
   if (index32)
      model->GetMutableField("value").SetColumnRepresentatives({{ROOT::ENTupleColumnType::kIndex32,
                                                                  ROOT::ENTupleColumnType::kChar}});
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(16);
   options.SetMaxUnzippedPageSize(16);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (unsigned i = 0; i < entries; ++i) {
      *text = value(i);
      *number = i;
      writer->Fill();
      if (i == 4 || i == 9)
         writer->CommitCluster(true);
   }
}

void inspect(const char *path, bool index32)
{
   auto reader = ROOT::RNTupleReader::Open("events", path);
   require(reader->GetNEntries() == entries);
   auto text = reader->GetView<std::string>("value");
   auto number = reader->GetView<std::int32_t>("entry");
   for (auto i : reader->GetEntryRange())
      require(text(i) == value(i) && number(i) == std::int32_t(i));
   const auto &desc = reader->GetDescriptor();
   require(desc.GetNPhysicalColumns() == 3 && desc.GetNClusters() == 3);
   require(desc.GetFieldDescriptor(0).GetTypeName() == "std::string");
   const auto &index = desc.GetColumnDescriptor(0);
   const auto &data = desc.GetColumnDescriptor(1);
   require(index.GetFieldId() == 0 && index.GetType() == (index32 ? ROOT::ENTupleColumnType::kIndex32
                                                               : ROOT::ENTupleColumnType::kIndex64));
   require(data.GetFieldId() == 0 && data.GetType() == ROOT::ENTupleColumnType::kChar);
   require(index.GetBitsOnStorage() == (index32 ? 32 : 64) && data.GetBitsOnStorage() == 8);
   std::cout << "encoding " << index.GetBitsOnStorage() << " Char " << data.GetBitsOnStorage() << '\n';
   for (const auto &cluster : desc.GetClusterIterable()) {
      require(cluster.GetNEntries() == 5);
      for (unsigned column = 0; column < 3; ++column) {
         const auto &range = cluster.GetColumnRange(column);
         const auto &pages = cluster.GetPageRange(column).GetPageInfos();
         if (column == 1)
            require((range.GetNElements() == 0 && pages.empty()) == (cluster.GetId() == 1));
         std::cout << "column " << cluster.GetId() << ' ' << column << ' ' << range.GetFirstElementIndex() << ' '
                   << range.GetNElements() << ' ' << pages.size() << '\n';
         for (const auto &page : pages) {
            require(page.HasChecksum());
            std::cout << "page " << cluster.GetId() << ' ' << column << ' ' << page.GetNElements() << ' '
                      << page.GetLocator().GetPosition<std::uint64_t>() << ' '
                      << page.GetLocator().GetNBytesOnStorage() << '\n';
         }
      }
   }
}

int main(int argc, char **argv)
{
   require(argc == 4);
   const bool index32 = std::string(argv[3]) == "index32";
   if (std::string(argv[1]) == "generate")
      generate(argv[2], index32);
   else
      inspect(argv[2], index32);
}
