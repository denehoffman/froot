#include <ROOT/RNTuple.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleSerialize.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TFile.h>
#include <TNamed.h>
#include <TTree.h>

#include <array>
#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <string>
#include <vector>

void require(bool condition)
{
   if (!condition)
      throw std::runtime_error("unexpected ROOT fixture");
}

void generate(const char *path, bool compressed)
{
   TFile file((std::string(path) + "?reproducible=discovery.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(compressed ? 106 : 0);
   {
      auto model = ROOT::RNTupleModel::Create();
      model->SetDescription(compressed ? std::string(2048, 'z') : "event metadata");
      auto event = model->MakeField<std::int32_t>("event");
      auto hits = model->MakeField<std::vector<std::int32_t>>("hits");
      auto pair = model->MakeField<std::array<float, 2>>("pair");
      auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
      *event = 42;
      *hits = {1, 2, 3};
      *pair = {1.5f, -1.5f};
      writer->Fill();
      writer->CommitCluster(true);
      *event = 99;
      hits->clear();
      *pair = {2.5f, -2.5f};
      writer->Fill();
   }
   if (!compressed) {
      TTree legacy("legacy", "mixed container");
      std::int32_t value = 17;
      legacy.Branch("value", &value);
      legacy.Fill();
      legacy.Write();
      TNamed label("label", "ordinary object");
      label.Write();
      auto *nested = file.mkdir("hits.v1");
      require(nested != nullptr);
      auto model = ROOT::RNTupleModel::Create();
      model->MakeField<std::int32_t>("value");
      auto writer = ROOT::RNTupleWriter::Append(std::move(model), "empty", *nested, options);
   }
   file.Close();
}

void inspect(TDirectory &directory, const char *name, bool empty, bool compressed)
{
   const auto *anchor = directory.Get<ROOT::RNTuple>(name);
   require(anchor != nullptr);
   require(anchor->GetVersionEpoch() == 1 && anchor->GetVersionMajor() == 0 &&
           anchor->GetVersionMinor() == 2 && anchor->GetVersionPatch() == 0);
   require((anchor->GetNBytesHeader() < anchor->GetLenHeader()) == compressed);
   require((anchor->GetNBytesFooter() < anchor->GetLenFooter()) == compressed);
   auto reader = ROOT::RNTupleReader::Open(ROOT::RNTupleModel::CreateBare(), *anchor);
   require(reader->GetNEntries() == (empty ? 0 : 2));
   if (!empty) {
      auto event = reader->GetView<std::int32_t>("event");
      auto hits = reader->GetView<std::vector<std::int32_t>>("hits");
      auto pair = reader->GetView<std::array<float, 2>>("pair");
      require(event(0) == 42 && event(1) == 99 && hits(0) == std::vector<std::int32_t>{1, 2, 3} &&
              hits(1).empty() && pair(0) == std::array<float, 2>{1.5f, -1.5f} &&
              pair(1) == std::array<float, 2>{2.5f, -2.5f});
   }
   const auto &desc = reader->GetDescriptor();
   std::cout << "ntuple " << name << " entries " << reader->GetNEntries() << " header " << anchor->GetSeekHeader()
             << ' ' << anchor->GetNBytesHeader() << ' ' << anchor->GetLenHeader() << " footer "
             << anchor->GetSeekFooter() << ' ' << anchor->GetNBytesFooter() << ' ' << anchor->GetLenFooter() << '\n';
   auto fields = [&](auto &&visit, ROOT::DescriptorId_t parent) -> void {
      for (const auto &field : desc.GetFieldIterable(parent)) {
         std::cout << "field " << field.GetId() << ' ' << field.GetParentId() << ' ' << field.GetFieldName() << ' '
                   << field.GetTypeName() << '\n';
         visit(visit, field.GetId());
      }
   };
   fields(fields, desc.GetFieldZeroId());
   for (const auto &column : desc.GetColumnIterable()) {
      unsigned char code[2];
      ROOT::Internal::RNTupleSerializer::SerializeColumnType(column.GetType(), code).Unwrap();
      std::cout << "column " << column.GetPhysicalId() << ' ' << column.GetFieldId() << ' '
                << (code[0] | (unsigned(code[1]) << 8)) << ' ' << column.GetBitsOnStorage() << '\n';
   }
   for (const auto &group : desc.GetClusterGroupIterable())
      std::cout << "group " << group.GetMinEntry() << ' ' << group.GetEntrySpan() << ' ' << group.GetNClusters() << '\n';
}

int main(int argc, char **argv)
{
   require(argc == 4);
   bool compressed = std::string(argv[3]) == "compressed";
   if (std::string(argv[1]) == "generate") {
      generate(argv[2], compressed);
      return 0;
   }
   TFile file(argv[2]);
   require(!file.IsZombie());
   inspect(file, "events", false, compressed);
   if (!compressed) {
      auto *nested = file.GetDirectory("hits.v1");
      require(nested != nullptr);
      inspect(*nested, "empty", true, false);
      auto *tree = file.Get<TTree>("legacy");
      std::int32_t value = 0;
      require(tree && tree->GetEntries() == 1 && tree->SetBranchAddress("value", &value) >= 0 &&
              tree->GetEntry(0) > 0 && value == 17);
      const auto *label = file.Get<TNamed>("label");
      require(label && std::string(label->GetTitle()) == "ordinary object");
   }
}
