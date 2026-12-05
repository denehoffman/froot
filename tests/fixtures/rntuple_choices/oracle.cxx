#include <ROOT/RColumn.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <ROOT/RPageStorage.hxx>
#include <TFile.h>

#include <bit>
#include <cstdint>
#include <iostream>
#include <optional>
#include <stdexcept>
#include <string>
#include <variant>

using Maybe = std::optional<std::int32_t>;
using Choice = std::variant<std::int32_t, double>;
constexpr unsigned entries = 15;

void require(bool condition)
{
   if (!condition)
      throw std::runtime_error("unexpected RNTuple choice fixture");
}

Maybe maybe(unsigned i)
{
   if (i % 3 == 0 || (i >= 5 && i < 10))
      return std::nullopt;
   return int(i) * 5 - 43;
}

std::int32_t integer(unsigned i) { return int(i) * 9 - 100; }

std::uint64_t real_bits(unsigned i)
{
   return i == 1 ? 0x8000000000000000ULL : 0x7ff8000000000040ULL + i;
}

unsigned tag(unsigned i, bool written)
{
   return written && (i == 2 || i == 7 || i == 11) ? 0 : 1 + i % 2;
}

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=choices.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto optional = model->MakeField<Maybe>("maybe");
   auto variant = model->MakeField<Choice>("choice");
   model->GetMutableField("maybe").SetColumnRepresentatives({{ROOT::ENTupleColumnType::kIndex32}});
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(24);
   options.SetMaxUnzippedPageSize(24);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (unsigned i = 0; i < entries; ++i) {
      *optional = maybe(i);
      if (tag(i, false) == 1)
         *variant = integer(i);
      else
         *variant = std::bit_cast<double>(real_bits(i));
      writer->Fill();
      if (i == 4 || i == 9)
         writer->CommitCluster(true);
   }
}

void inspect(const char *path, bool written)
{
   using ROOT::Internal::RColumn;
   using ROOT::Internal::RColumnSwitch;
   auto reader = ROOT::RNTupleReader::Open("events", path);
   require(reader->GetNEntries() == entries);
   auto optional = reader->GetView<Maybe>("maybe");
   auto variant = reader->GetView<Choice>("choice");
   auto source = ROOT::Internal::RPageSource::Create("events", path);
   source->Attach();
   const auto desc = source->GetSharedDescriptorGuard()->Clone();
   require(desc.GetNPhysicalColumns() == 5 && desc.GetNClusters() == 3);
   const auto &switchDesc = desc.GetColumnDescriptor(2);
   require(switchDesc.GetType() == ROOT::ENTupleColumnType::kSwitch);
   auto switches = RColumn::Create<RColumnSwitch>(switchDesc.GetType(), switchDesc.GetIndex(), 0);
   switches->ConnectPageSource(switchDesc.GetFieldId(), *source);
   using CT = ROOT::ENTupleColumnType;
   require(desc.GetColumnDescriptor(0).GetType() == (written ? CT::kIndex64 : CT::kIndex32));
   for (unsigned i = 0; i < 5; ++i) {
      const auto &field = desc.GetFieldDescriptor(i);
      std::cout << "field " << i << ' ' << field.GetParentId() << ' ' << int(field.GetStructure())
                << ' ' << field.GetFieldVersion() << ' ' << field.GetTypeVersion()
                << ' ' << field.GetFieldName() << ' ' << field.GetTypeName() << '\n';
      const auto &column = desc.GetColumnDescriptor(i);
      std::cout << "encoding " << i << ' ' << column.GetFieldId() << ' '
                << int(column.GetType()) << ' ' << column.GetBitsOnStorage() << '\n';
   }
   for (const auto &cluster : desc.GetClusterIterable()) {
      require(cluster.GetNEntries() == 5);
      unsigned caseCounts[2]{};
      for (unsigned local = 0; local < cluster.GetNEntries(); ++local) {
         auto entry = cluster.GetFirstEntryIndex() + local;
         require(optional(entry) == maybe(entry));
         RColumnSwitch value{};
         switches->Read(ROOT::RNTupleLocalIndex(cluster.GetId(), local), &value);
         const auto expected = tag(entry, written);
         require(value.GetTag() == expected);
         require(value.GetIndex() == (expected == 0 ? 0 : caseCounts[expected - 1]++));
         if (expected == 1)
            require(std::get<std::int32_t>(variant(entry)) == integer(entry));
         if (expected == 2)
            require(std::bit_cast<std::uint64_t>(std::get<double>(variant(entry))) == real_bits(entry));
         std::cout << "switch " << entry << ' ' << value.GetTag() << ' ' << value.GetIndex() << '\n';
      }
      for (unsigned column = 0; column < 5; ++column) {
         const auto &range = cluster.GetColumnRange(column);
         const auto &pages = cluster.GetPageRange(column).GetPageInfos();
         std::cout << "column " << cluster.GetId() << ' ' << column << ' ' << range.GetFirstElementIndex()
                   << ' ' << range.GetNElements() << ' ' << pages.size() << '\n';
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
   const std::string mode = argv[1];
   if (mode == "generate")
      generate(argv[2]);
   else
      inspect(argv[2], mode == "written");
}
