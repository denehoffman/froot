#include <ROOT/RField.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleSerialize.hxx>
#include <ROOT/RNTupleTypes.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TFile.h>

#include <cstdint>
#include <iostream>
#include <source_location>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

using Points = std::vector<std::pair<std::int32_t, double>>;
using Cardinality = ROOT::RNTupleCardinality<std::uint64_t>;
using Type = ROOT::ENTupleColumnType;
constexpr unsigned entries = 18;

void require(bool condition, std::source_location where = std::source_location::current())
{
   if (!condition)
      throw std::runtime_error("unexpected RNTuple projection fixture at line " + std::to_string(where.line()));
}

std::int32_t event(unsigned row) { return int(row * 77) - 600; }

Points points(unsigned row)
{
   Points result;
   for (unsigned col = 0; col < row % 5; ++col)
      result.emplace_back(event(row) - int(col) * 9, double(row * 2 + col) / 4);
   return result;
}

std::string label(unsigned row)
{
   if (row >= 6 && row < 12)
      return {};
   std::string result;
   for (unsigned col = 0; col < row % 5 * 11; ++col)
      result.push_back(char((row * 17 + col * 29) & 0xff));
   return result;
}

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=aliases.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto eventField = model->MakeField<std::int32_t>("event");
   auto pointsField = model->MakeField<Points>("points");
   auto labelField = model->MakeField<std::string>("label");
   auto quality = model->MakeField<float>("quality");
   for (auto name : {"event", "points._0._0"})
      model->GetMutableField(name).SetColumnRepresentatives({{Type::kInt32}, {Type::kSplitInt32}});
   model->GetMutableField("points").SetColumnRepresentatives({{Type::kIndex32}, {Type::kSplitIndex64}});
   model->GetMutableField("label").SetColumnRepresentatives({{Type::kIndex32, Type::kChar},
                                                           {Type::kSplitIndex64, Type::kChar}});
   model->GetMutableField("quality").SetColumnRepresentatives({{Type::kReal16}, {Type::kReal32}});
   model->AddProjectedField(ROOT::RFieldBase::Create("alias", "std::int32_t").Unwrap(),
                            [](const std::string &) { return "event"; }).ThrowOnError();
   model->AddProjectedField(ROOT::RFieldBase::Create("xs", "std::vector<std::int32_t>").Unwrap(),
                            [](const std::string &name) { return name == "xs" ? "points" : "points._0._0"; })
      .ThrowOnError();
   model->AddProjectedField(ROOT::RFieldBase::Create("length", "ROOT::RNTupleCardinality<std::uint64_t>").Unwrap(),
                            [](const std::string &) { return "points"; }).ThrowOnError();
   model->AddProjectedField(ROOT::RFieldBase::Create("copy", "std::string").Unwrap(),
                            [](const std::string &) { return "label"; }).ThrowOnError();
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(16);
   options.SetMaxUnzippedPageSize(16);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (unsigned i = 0; i < entries; ++i) {
      *eventField = event(i);
      *pointsField = points(i);
      *labelField = label(i);
      *quality = float(i) / 2;
      writer->Fill();
      if (i == 5 || i == 11) {
         writer->CommitCluster(true);
         for (auto name : {"event", "points", "points._0._0", "label", "quality"})
            ROOT::Internal::RFieldRepresentationModifier::SetPrimaryColumnRepresentation(
               const_cast<ROOT::RFieldBase &>(writer->GetModel().GetConstField(name)), i == 5 ? 1 : 0);
      }
   }
}

void inspect(const char *path)
{
   auto reader = ROOT::RNTupleReader::Open("events", path);
   require(reader->GetNEntries() == entries);
   auto events = reader->GetView<std::int32_t>("event");
   auto alias = reader->GetView<std::int32_t>("alias");
   auto actual = reader->GetView<Points>("points");
   auto xs = reader->GetView<std::vector<std::int32_t>>("xs");
   auto length = reader->GetView<Cardinality>("length");
   auto labels = reader->GetView<std::string>("label");
   auto copy = reader->GetView<std::string>("copy");
   auto quality = reader->GetView<float>("quality");
   for (auto row : reader->GetEntryRange()) {
      const auto expected = points(row);
      require(events(row) == event(row) && alias(row) == event(row));
      require(actual(row) == expected);
      require(std::uint64_t(length(row)) == expected.size() && xs(row).size() == expected.size());
      for (unsigned i = 0; i < expected.size(); ++i)
         require(xs(row)[i] == expected[i].first);
      require(labels(row) == label(row) && copy(row) == label(row));
      require(quality(row) == float(row) / 2);
   }

   const auto &desc = reader->GetDescriptor();
   require(desc.GetNPhysicalColumns() == 13 && desc.GetNClusters() == 3);
   for (auto name : {"alias", "xs", "xs._0", "length", "copy"}) {
      const auto &field = desc.GetFieldDescriptor(desc.FindFieldId(name));
      require(field.IsProjectedField());
      std::cout << "projection " << name << ' ' << field.GetId() << ' ' << field.GetProjectionSourceId() << '\n';
      for (const auto &column : desc.GetColumnIterable(field.GetId())) {
         require(column.IsAliasColumn());
         std::cout << "alias " << name << ' ' << column.GetPhysicalId() << ' '
                   << column.GetRepresentationIndex() << ' ' << column.GetIndex() << '\n';
      }
   }
   for (unsigned i = 0; i < desc.GetNPhysicalColumns(); ++i) {
      const auto &column = desc.GetColumnDescriptor(i);
      unsigned char code[2];
      ROOT::Internal::RNTupleSerializer::SerializeColumnType(column.GetType(), code).Unwrap();
      std::cout << "encoding " << i << ' ' << column.GetFieldId() << ' ' << (code[0] | unsigned(code[1]) << 8)
                << ' ' << column.GetBitsOnStorage() << ' ' << column.GetRepresentationIndex() << '\n';
      const bool switches = desc.GetFieldDescriptor(column.GetFieldId()).GetFieldName() != "_1";
      for (const auto &cluster : desc.GetClusterIterable()) {
         const auto &range = cluster.GetColumnRange(i);
         require(range.IsSuppressed() == (switches && column.GetRepresentationIndex() != (cluster.GetId() == 1 ? 1 : 0)));
         if (range.IsSuppressed()) {
            std::cout << "column " << cluster.GetId() << ' ' << i << " 1\n";
            continue;
         }
         const auto &pages = cluster.GetPageRange(i).GetPageInfos();
         std::cout << "column " << cluster.GetId() << ' ' << i << ' ' << range.IsSuppressed()
                   << ' ' << range.GetFirstElementIndex() << ' ' << range.GetNElements() << ' ' << pages.size() << '\n';
         for (const auto &page : pages) {
            require(page.HasChecksum());
            std::cout << "page " << cluster.GetId() << ' ' << i << ' ' << page.GetNElements() << ' '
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
