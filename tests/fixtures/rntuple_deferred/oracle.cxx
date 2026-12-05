#include <ROOT/RColumn.hxx>
#include <ROOT/RField.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <ROOT/RPageStorage.hxx>
#include <TFile.h>
#include <array>
#include <cstdint>
#include <iostream>
#include <memory>
#include <optional>
#include <stdexcept>
#include <string>
#include <variant>
#include <vector>

namespace {
using Maybe = std::optional<std::int32_t>;
using Choice = std::variant<std::int32_t, double>;
using Pair = std::array<std::int32_t, 2>;

void check(bool condition)
{
   if (!condition)
      throw std::runtime_error("deferred ROOT fixture differs from expected layout or values");
}

std::string label(int i) { return i < 6 ? "" : "label-" + std::to_string(i); }
std::vector<std::int32_t> hits(int i)
{
   return i < 6 || i % 2 ? std::vector<std::int32_t>{} : std::vector<std::int32_t>{-i, i + 10};
}
Maybe maybe(int i) { return i < 6 || i % 2 == 0 ? std::nullopt : Maybe{-3 * i}; }

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=deferred.root").c_str(), "RECREATE");
   check(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto entry = model->MakeField<std::int32_t>("entry");
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(32);
   options.SetMaxUnzippedPageSize(64);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   std::shared_ptr<std::int32_t> scalar;
   std::shared_ptr<bool> flag;
   std::shared_ptr<Pair> pair;
   std::shared_ptr<std::string> name;
   std::shared_ptr<std::vector<std::int32_t>> values;
   std::shared_ptr<Maybe> optional;
   std::shared_ptr<Choice> choice;
   std::shared_ptr<double> last;
   for (int i = 0; i < 14; ++i) {
      if (i == 2 || i == 6 || i == 11)
         writer->CommitCluster();
      if (i == 6 || i == 11)
         ROOT::Internal::RFieldRepresentationModifier::SetPrimaryColumnRepresentation(
            const_cast<ROOT::RFieldBase &>(writer->GetModel().GetConstField("scalar")), i == 6 ? 1 : 0);
      if (i == 4 || i == 9) {
         writer->CommitCluster(true);
         auto updater = writer->CreateModelUpdater();
         updater->BeginUpdate();
         if (i == 4) {
            auto field = std::make_unique<ROOT::RField<std::int32_t>>("scalar");
            using Type = ROOT::ENTupleColumnType;
            field->SetColumnRepresentatives({{Type::kInt32}, {Type::kSplitInt32}});
            updater->AddField(std::move(field));
            flag = updater->MakeField<bool>("flag");
            pair = updater->MakeField<Pair>("pair");
            name = updater->MakeField<std::string>("label");
            values = updater->MakeField<std::vector<std::int32_t>>("hits");
            optional = updater->MakeField<Maybe>("maybe");
            choice = updater->MakeField<Choice>("choice");
         } else {
            last = updater->MakeField<double>("last");
            updater->AddProjectedField(std::make_unique<ROOT::RField<std::int32_t>>("copy"),
                                       [](const std::string &) { return "scalar"; }).ThrowOnError();
         }
         updater->CommitUpdate();
         if (i == 4)
            scalar = writer->GetModel().GetDefaultEntry().GetPtr<std::int32_t>("scalar");
      }
      *entry = i;
      if (scalar) {
         *scalar = -10 * i;
         *flag = i % 2 != 0;
         *pair = {i, -i};
         *name = label(i);
         *values = hits(i);
         *optional = maybe(i);
         *choice = i % 2 == 0 ? Choice{10 * i} : Choice{i + .25};
      }
      if (last)
         *last = i + .5;
      writer->Fill();
   }
}

void verify(const char *path)
{
   auto source = ROOT::Internal::RPageSource::Create("events", path);
   source->Attach();
   const auto descriptor = source->GetSharedDescriptorGuard()->Clone();
   check(descriptor.GetHeaderExtension() != nullptr);
   for (auto name : {"scalar", "flag", "pair", "label", "hits", "maybe", "choice", "last"}) {
      const auto field = descriptor.FindFieldId(name);
      const auto principal = name == std::string("pair") ? descriptor.FindFieldId("_0", field) : field;
      const auto id = descriptor.FindPhysicalColumnId(principal, 0, 0);
      const auto &column = descriptor.GetColumnDescriptor(id);
      const auto expected = name == std::string("pair") ? 8U : (name == std::string("last") ? 9U : 4U);
      check(column.GetFirstElementIndex() == expected && !column.IsSuppressedDeferredColumn());
      std::cout << "first " << name << ' ' << id << ' ' << expected << '\n';
   }

   const auto scalarField = descriptor.FindFieldId("scalar");
   const auto alternative = descriptor.FindPhysicalColumnId(scalarField, 0, 1);
   const auto &alternativeColumn = descriptor.GetColumnDescriptor(alternative);
   check(alternativeColumn.GetFirstElementIndex() == 4 && alternativeColumn.IsSuppressedDeferredColumn());
   std::cout << "first suppressed-scalar " << alternative << " -4\n";
   const auto choiceField = descriptor.FindFieldId("choice");
   const auto choiceId = descriptor.FindPhysicalColumnId(choiceField, 0, 0);
   const auto &choiceColumn = descriptor.GetColumnDescriptor(choiceId);
   using Switch = ROOT::Internal::RColumnSwitch;
   auto switches = ROOT::Internal::RColumn::Create<Switch>(choiceColumn.GetType(), 0, 0);
   switches->ConnectPageSource(choiceField, *source);

   auto reader = ROOT::RNTupleReader::Open("events", path);
   auto entry = reader->GetView<std::int32_t>("entry");
   auto scalar = reader->GetView<std::int32_t>("scalar");
   auto flag = reader->GetView<bool>("flag");
   auto pair = reader->GetView<Pair>("pair");
   auto name = reader->GetView<std::string>("label");
   auto values = reader->GetView<std::vector<std::int32_t>>("hits");
   auto optional = reader->GetView<Maybe>("maybe");
   auto choice = reader->GetView<Choice>("choice");
   auto last = reader->GetView<double>("last");
   auto copy = reader->GetView<std::int32_t>("copy");
   check(reader->GetNEntries() == 14);
   for (const auto &cluster : descriptor.GetClusterIterable()) {
      const auto &switchPages = cluster.GetPageRange(choiceId).GetPageInfos();
      check(!switchPages.empty());
      for (const auto &page : switchPages)
         check((page.GetLocator().GetType() == ROOT::RNTupleLocator::kTypePageZero) ==
               (cluster.GetFirstEntryIndex() < 4));
      for (std::uint64_t local = 0; local < cluster.GetNEntries(); ++local) {
         const auto i = static_cast<int>(cluster.GetFirstEntryIndex() + local);
         check(entry(i) == i && scalar(i) == (i < 4 ? 0 : -10 * i) && copy(i) == scalar(i));
         check(cluster.GetColumnRange(alternative).IsSuppressed() == (i < 6 || i >= 11));
         check(flag(i) == (i >= 4 && i % 2 != 0));
         check(pair(i) == (i < 4 ? Pair{0, 0} : Pair{i, -i}));
         check(name(i) == label(i) && values(i) == hits(i) && optional(i) == maybe(i));
         check(last(i) == (i < 9 ? 0. : i + .5));
         Switch value;
         switches->Read(ROOT::RNTupleLocalIndex(cluster.GetId(), local), &value);
         if (i < 4)
            check(value.GetTag() == 0 && value.GetIndex() == 0);
         else if (i % 2 == 0)
            check(value.GetTag() == 1 && std::get<std::int32_t>(choice(i)) == 10 * i);
         else
            check(value.GetTag() == 2 && std::get<double>(choice(i)) == i + .25);
      }
   }
}
} // namespace

int main(int argc, char **argv)
{
   if (argc != 3)
      return 2;
   const std::string mode = argv[1];
   if (mode == "generate")
      generate(argv[2]);
   else if (mode != "verify")
      return 2;
   verify(argv[2]);
}
