#include <ROOT/RColumn.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleSerialize.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <ROOT/RPageStorage.hxx>
#include <TFile.h>

#include <array>
#include <cstdint>
#include <iostream>
#include <optional>
#include <source_location>
#include <stdexcept>
#include <string>
#include <vector>

using Type = ROOT::ENTupleColumnType;
using Nested = std::vector<std::vector<std::int32_t>>;
using Maybe = std::optional<std::int32_t>;
constexpr unsigned entries = 30;

struct Profile {
   Type type;
   unsigned code;
};

Profile get_profile(const std::string &name)
{
   if (name == "index32") return {Type::kIndex32, 0x0e};
   if (name == "index64") return {Type::kIndex64, 0x0f};
   if (name == "split32") return {Type::kSplitIndex32, 0x1a};
   if (name == "split64") return {Type::kSplitIndex64, 0x1b};
   throw std::runtime_error("unrecognized index profile");
}

void require(bool condition, std::source_location where = std::source_location::current())
{
   if (!condition)
      throw std::runtime_error("unexpected RNTuple index fixture at line " + std::to_string(where.line()));
}

bool empty_cluster(unsigned row)
{
   return row >= 10 && row < 20;
}

std::string text(unsigned row)
{
   if (empty_cluster(row) || row % 5 == 0)
      return {};
   if (row % 5 == 2)
      return {'a', '\0', char(0xff), char(row)};
   std::string result;
   for (unsigned i = 0; i < row % 5 * 13; ++i)
      result.push_back(char((row * 11 + i * 71) & 0xff));
   return result;
}

Nested values(unsigned row)
{
   if (empty_cluster(row))
      return {};
   Nested result(row % 4);
   for (unsigned j = 0; j < result.size(); ++j)
      for (unsigned k = 0; k < (row + j * 2) % 5; ++k)
         result[j].push_back(int(row * 100 + j * 10 + k) - 1900);
   return result;
}

Maybe maybe(unsigned row)
{
   if (empty_cluster(row) || row % 3 == 0)
      return std::nullopt;
   return int(row) * 17 - 100;
}

void generate(const char *path, Profile profile)
{
   TFile file((std::string(path) + "?reproducible=indexes.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto stringField = model->MakeField<std::string>("text");
   auto nestedField = model->MakeField<Nested>("nested");
   auto optionalField = model->MakeField<Maybe>("maybe");
   model->GetMutableField("text").SetColumnRepresentatives({{profile.type, Type::kChar}});
   for (auto field : {"nested", "nested._0", "maybe"})
      model->GetMutableField(field).SetColumnRepresentatives({{profile.type}});
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   const auto pageBytes = profile.code == 0x0e || profile.code == 0x1a ? 32 : 16;
   options.SetInitialUnzippedPageSize(pageBytes);
   options.SetMaxUnzippedPageSize(pageBytes);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (unsigned i = 0; i < entries; ++i) {
      *stringField = text(i);
      *nestedField = values(i);
      *optionalField = maybe(i);
      writer->Fill();
      if (i == 9 || i == 19)
         writer->CommitCluster(true);
   }
}

void inspect(const char *path, Profile profile)
{
   using ROOT::Internal::RColumn;
   using ROOT::Internal::RColumnIndex;
   auto reader = ROOT::RNTupleReader::Open("events", path);
   require(reader->GetNEntries() == entries);
   auto strings = reader->GetView<std::string>("text");
   auto nested = reader->GetView<Nested>("nested");
   auto optional = reader->GetView<Maybe>("maybe");
   for (auto row : reader->GetEntryRange())
      require(strings(row) == text(row) && nested(row) == values(row) && optional(row) == maybe(row));

   auto source = ROOT::Internal::RPageSource::Create("events", path);
   source->Attach();
   auto desc = source->GetSharedDescriptorGuard()->Clone();
   require(desc.GetNPhysicalColumns() == 7 && desc.GetNClusters() == 3);
   for (unsigned id = 0; id < 7; ++id) {
      const auto &column = desc.GetColumnDescriptor(id);
      const auto expected = id == 1 ? 0x02 : id == 4 || id == 6 ? 0x07 : profile.code;
      unsigned char bytes[2];
      ROOT::Internal::RNTupleSerializer::SerializeColumnType(column.GetType(), bytes).Unwrap();
      require((bytes[0] | unsigned(bytes[1]) << 8) == expected);
      std::cout << "encoding " << id << ' ' << column.GetFieldId() << ' '
                << expected << ' ' << column.GetBitsOnStorage() << '\n';
      std::unique_ptr<RColumn> index;
      if (expected == profile.code) {
         index = RColumn::Create<RColumnIndex>(column.GetType(), column.GetIndex(), 0);
         index->ConnectPageSource(column.GetFieldId(), *source);
      }
      for (const auto &cluster : desc.GetClusterIterable()) {
         require(cluster.GetNEntries() == 10);
         const auto clusterID = cluster.GetId();
         const auto &range = cluster.GetColumnRange(id);
         const auto &pages = cluster.GetPageRange(id).GetPageInfos();
         std::cout << "column " << clusterID << ' ' << id << ' ' << range.GetFirstElementIndex()
                   << ' ' << range.GetNElements() << ' ' << pages.size() << '\n';
         for (const auto &page : pages) {
            require(page.HasChecksum());
            std::cout << "page " << clusterID << ' ' << id << ' ' << page.GetNElements() << ' '
                      << page.GetLocator().GetPosition<std::uint64_t>() << ' '
                      << page.GetLocator().GetNBytesOnStorage() << '\n';
         }
         if (!index)
            continue;
         std::vector<std::uint64_t> ends;
         std::uint64_t end = 0;
         for (unsigned row = cluster.GetFirstEntryIndex(); row < cluster.GetFirstEntryIndex() + 10; ++row) {
            if (id == 3) {
               for (const auto &inner : values(row)) {
                  end += inner.size();
                  ends.push_back(end);
               }
            } else {
               end += id == 0 ? text(row).size() : id == 2 ? values(row).size() : unsigned(maybe(row).has_value());
               ends.push_back(end);
            }
         }
         require(ends.size() == range.GetNElements());
         for (unsigned i = 0; i < ends.size(); ++i) {
            RColumnIndex value{};
            index->Read(ROOT::RNTupleLocalIndex(clusterID, i), &value);
            require(std::uint64_t(value) == ends[i]);
            std::cout << "index " << clusterID << ' ' << id << ' ' << i << ' ' << ends[i] << '\n';
         }
      }
   }
}

int main(int argc, char **argv)
{
   require(argc == 4);
   const auto profile = get_profile(argv[3]);
   if (std::string(argv[1]) == "generate")
      generate(argv[2], profile);
   else
      inspect(argv[2], profile);
}
