#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TFile.h>

#include <array>
#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

using Record = std::pair<std::int32_t, std::uint64_t>;
using Nested = std::vector<std::vector<Record>>;
using Flat = std::vector<std::array<std::int32_t, 2>>;

constexpr unsigned entries = 15;

void require(bool condition)
{
   if (!condition)
      throw std::runtime_error("unexpected RNTuple composite fixture");
}

Record value(unsigned i, unsigned j = 0, unsigned k = 0)
{
   return {int(i * 100 + j * 10 + k) - 700, (1ULL << 63) + i * 100 + j * 10 + k};
}

Nested nested(unsigned i)
{
   Nested result((i >= 5 && i < 10) ? 0 : i % 4);
   for (unsigned j = 0; j < result.size(); ++j)
      for (unsigned k = 0; k < (i + 2 * j) % 5; ++k)
         result[j].push_back(value(i, j, k));
   return result;
}

Flat flat(unsigned i)
{
   Flat result;
   for (unsigned j = 0; j < i % 3; ++j)
      result.push_back({int(i * 10 + j), -1 - int(i * 10 + j)});
   return result;
}

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=composites.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto pair = model->MakeField<Record>("pair");
   auto records = model->MakeField<Nested>("nested");
   auto arrays = model->MakeField<Flat>("flat");
   model->GetMutableField("flat").SetColumnRepresentatives({{ROOT::ENTupleColumnType::kIndex32}});
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(16);
   options.SetMaxUnzippedPageSize(16);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (unsigned i = 0; i < entries; ++i) {
      *pair = value(i);
      *records = nested(i);
      *arrays = flat(i);
      writer->Fill();
      if (i == 4 || i == 9)
         writer->CommitCluster(true);
   }
}

void inspect(const char *path)
{
   auto reader = ROOT::RNTupleReader::Open("events", path);
   require(reader->GetNEntries() == entries);
   auto pair = reader->GetView<Record>("pair");
   auto records = reader->GetView<Nested>("nested");
   auto arrays = reader->GetView<Flat>("flat");
   for (auto i : reader->GetEntryRange())
      require(pair(i) == value(i) && records(i) == nested(i) && arrays(i) == flat(i));
   const auto &desc = reader->GetDescriptor();
   require(desc.GetNPhysicalColumns() == 8 && desc.GetNClusters() == 3);
   for (unsigned i = 0; i < 11; ++i) {
      const auto &field = desc.GetFieldDescriptor(i);
      std::cout << "field " << i << ' ' << field.GetParentId() << ' '
                << int(field.GetStructure()) << ' ' << field.GetFieldVersion() << ' '
                << field.GetTypeVersion() << ' ' << field.GetFieldName() << ' '
                << field.GetTypeName() << '\n';
   }
   for (unsigned i = 0; i < 8; ++i) {
      const auto &column = desc.GetColumnDescriptor(i);
      std::cout << "encoding " << i << ' ' << column.GetFieldId() << ' '
                << int(column.GetType()) << ' ' << column.GetBitsOnStorage() << '\n';
   }
   for (const auto &cluster : desc.GetClusterIterable()) {
      require(cluster.GetNEntries() == 5);
      for (unsigned column = 0; column < 8; ++column) {
         const auto &range = cluster.GetColumnRange(column);
         const auto &pages = cluster.GetPageRange(column).GetPageInfos();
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
   require(argc == 3);
   if (std::string(argv[1]) == "generate")
      generate(argv[2]);
   else
      inspect(argv[2]);
}
