#include <ROOT/RField.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TFile.h>

#include <cstdint>
#include <iostream>
#include <set>
#include <source_location>
#include <stdexcept>
#include <string>
#include <utility>

using Shared = std::pair<std::int32_t, std::int32_t>;
using Mixed = std::pair<std::int32_t, float>;
constexpr unsigned entries = 128;

void require(bool condition, std::source_location where = std::source_location::current())
{
   if (!condition)
      throw std::runtime_error("unexpected RNTuple shared page fixture at line " + std::to_string(where.line()));
}

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=shared.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto shared = model->MakeField<Shared>("shared");
   auto mixed = model->MakeField<Mixed>("mixed");
   auto event = model->MakeField<std::int32_t>("event");
   model->GetMutableField("mixed._1").SetColumnRepresentatives({{ROOT::ENTupleColumnType::kReal16}});
   model->AddProjectedField(ROOT::RFieldBase::Create("shared_alias", "std::int32_t").Unwrap(),
                            [](const std::string &) { return "shared._0"; }).ThrowOnError();
   model->AddProjectedField(ROOT::RFieldBase::Create("mixed_alias", "std::int32_t").Unwrap(),
                            [](const std::string &) { return "mixed._0"; }).ThrowOnError();
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(256);
   options.SetMaxUnzippedPageSize(256);
   options.SetEnablePageChecksums(true);
   options.SetEnableSamePageMerging(true);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (unsigned i = 0; i < entries; ++i) {
      const auto value = 17 - static_cast<std::int32_t>(i % 64);
      *shared = {value, value};
      *mixed = {-static_cast<std::int32_t>(i), static_cast<float>(i) * 0.5f};
      *event = 1000 + i;
      writer->Fill();
   }
}

void inspect(const char *path)
{
   auto reader = ROOT::RNTupleReader::Open("events", path);
   require(reader->GetNEntries() == entries);
   auto shared = reader->GetView<Shared>("shared");
   auto mixed = reader->GetView<Mixed>("mixed");
   auto event = reader->GetView<std::int32_t>("event");
   auto sharedAlias = reader->GetView<std::int32_t>("shared_alias");
   auto mixedAlias = reader->GetView<std::int32_t>("mixed_alias");
   for (auto i : reader->GetEntryRange()) {
      const auto value = 17 - static_cast<std::int32_t>(i % 64);
      require(shared(i) == Shared{value, value} && sharedAlias(i) == value);
      require(mixed(i) == Mixed{-static_cast<std::int32_t>(i), static_cast<float>(i) * 0.5f});
      require(mixedAlias(i) == -static_cast<std::int32_t>(i) && event(i) == 1000 + i);
   }
   const auto &desc = reader->GetDescriptor();
   require(desc.GetNPhysicalColumns() == 5 && desc.GetNClusters() == 1);
   std::set<std::uint64_t> sharedOffsets;
   unsigned merged = 0;
   for (unsigned id = 0; id < desc.GetNPhysicalColumns(); ++id) {
      const auto &column = desc.GetColumnDescriptor(id);
      const auto &field = desc.GetFieldDescriptor(column.GetFieldId());
      if (id == 3)
         require(column.GetType() == ROOT::ENTupleColumnType::kReal16);
      for (const auto &cluster : desc.GetClusterIterable()) {
         auto first = cluster.GetColumnRange(id).GetFirstElementIndex();
         for (const auto &page : cluster.GetPageRange(id).GetPageInfos()) {
            auto offset = page.GetLocator().GetPosition<std::uint64_t>();
            require(page.HasChecksum());
            std::cout << "page " << id << ' ' << first << ' ' << page.GetNElements() << ' '
                      << offset << ' ' << page.GetLocator().GetNBytesOnStorage() << '\n';
            if (id < 2) {
               sharedOffsets.insert(offset);
               ++merged;
            }
            first += page.GetNElements();
         }
      }
   }
   require(merged == 4 && sharedOffsets.size() == 1);
}

int main(int argc, char **argv)
{
   require(argc == 3);
   if (std::string(argv[1]) == "generate")
      generate(argv[2]);
   else
      inspect(argv[2]);
}
