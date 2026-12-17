#include <ROOT/RNTuple.hxx>
#include <ROOT/RNTupleAttrReading.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <TFile.h>
#include <TKey.h>
#include <TList.h>
#include <TNamed.h>
#include <TString.h>
#include <TStreamerInfo.h>
#include <TTree.h>
#include <TVector3.h>

#include <cstdint>
#include <initializer_list>
#include <iostream>
#include <source_location>
#include <stdexcept>
#include <string>

void require(bool condition, std::source_location where = std::source_location::current())
{
   if (!condition)
      throw std::runtime_error("unexpected mixed ROOT output at line " + std::to_string(where.line()));
}

void checkTree(TTree *tree, std::initializer_list<int> values)
{
   require(tree && tree->GetEntries() == static_cast<Long64_t>(values.size()));
   Int_t current = 0;
   require(tree->SetBranchAddress("value", &current) == 0);
   Long64_t index = 0;
   for (int value : values)
      require(tree->GetEntry(index++) > 0 && current == value);
   tree->ResetBranchAddresses();
}

void checkCycles(TFile &file)
{
   auto *dir = file.GetDirectory("analysis");
   require(dir && file.GetNkeys() == 1 && dir->GetNkeys() == 2);
   auto *treeKey = dir->GetKey("events", 1);
   auto *anchorKey = dir->GetKey("events");
   require(treeKey && std::string(treeKey->GetClassName()) == "TTree" && treeKey->GetCycle() == 1);
   require(anchorKey && std::string(anchorKey->GetClassName()) == "ROOT::RNTuple" && anchorKey->GetCycle() == 2);
   checkTree(dir->Get<TTree>("events;1"), {4, 8, 12});
   auto *anchor = dir->Get<ROOT::RNTuple>("events;2");
   require(anchor && anchorKey->GetSeekPdir() == dir->GetSeekDir());
   auto reader = ROOT::RNTupleReader::Open(*anchor);
   require(reader->GetNEntries() == 4);
   auto value = reader->GetView<int>("value");
   require(value(0) == 11 && value(1) == -7 && value(2) == 6 && value(3) == 20);
   std::cout << "cycles 1 2 anchors " << treeKey->GetSeekKey() << ' ' << anchorKey->GetSeekKey() << '\n';
}

void checkMetadata(TFile &file, int compression)
{
   auto *dir = file.GetDirectory("runs");
   auto *label = file.Get<TString>("label");
   require(file.GetNkeys() == 2 && dir && dir->GetNkeys() == 2 && label && *label == "mixed container");
   auto *tree = dir->Get<TTree>("legacy");
   checkTree(tree, {5, 6, 7});
   const auto *info = tree->GetUserInfo();
   require(info && std::string(info->GetName()) == "run notes" && info->GetSize() == 1);
   const auto *tag = dynamic_cast<const TNamed *>(info->At(0));
   require(tag && std::string(tag->GetName()) == "run" && std::string(tag->GetTitle()) == "beam data");
   const auto *catalog = file.GetStreamerInfoList();
   require(catalog && catalog->FindObject("TTree") && catalog->FindObject("TNamed"));
   const auto *vectorInfo = dynamic_cast<const TStreamerInfo *>(catalog->FindObject("TVector3"));
   require(vectorInfo && vectorInfo->GetClassVersion() == 3);

   auto *key = dir->GetKey("modern");
   auto *anchor = dir->Get<ROOT::RNTuple>("modern");
   require(key && anchor && key->GetSeekPdir() == dir->GetSeekDir());
   auto reader = ROOT::RNTupleReader::Open(*anchor);
   require(reader->GetNEntries() == 4);
   auto id = reader->GetView<std::int32_t>("id");
   auto position = reader->GetModel().GetDefaultEntry().GetPtr<TVector3>("position");
   require(position != nullptr);
   for (auto entry : reader->GetEntryRange()) {
      const double i = entry;
      require(id(entry) == 10 + static_cast<int>(entry));
      reader->LoadEntry(entry);
      const auto &v = *position;
      require(v.X() == -i - 0.5 && v.Y() == i + 0.25 && v.Z() == -3 * i - 0.125);
      require(v.GetUniqueID() == 300 + entry);
   }
   const auto &descriptor = reader->GetDescriptor();
   const auto &streamed = descriptor.GetFieldDescriptor(descriptor.FindFieldId("position"));
   require(streamed.GetTypeName() == "TVector3" && streamed.GetTypeVersion() == 3);
   for (const auto &cluster : descriptor.GetClusterIterable())
      for (unsigned column = 0; column < descriptor.GetNPhysicalColumns(); ++column)
         require(cluster.GetColumnRange(column).GetCompressionSettings() == static_cast<unsigned>(compression));
   require(descriptor.GetNAttributeSets() == 1 && !file.GetKey("quality") && !dir->GetKey("quality"));
   const auto &link = *descriptor.GetAttrSetIterable().begin();
   const auto hidden = link.GetAnchorLocator().GetPosition<std::uint64_t>();
   require(link.GetName() == "quality" && hidden < anchor->GetSeekFooter());
   auto attribute = reader->OpenAttributeSet("quality");
   require(attribute->GetNEntries() == 1);
   auto item = attribute->CreateEntry();
   const auto code = item->GetPtr<std::int32_t>("code");
   const auto range = attribute->LoadEntry(0, *item);
   require(range.GetStart() == 1 && range.GetLength() == 2 && *code == 42);
   std::cout << "mixed " << compression << " keys " << file.GetNkeys() << ' ' << dir->GetNkeys()
             << " anchors " << key->GetSeekKey() << ' ' << hidden << '\n';
}

int main(int argc, char **argv)
{
   require(argc == 3);
   TFile file(argv[1], "READ");
   require(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
   const std::string profile = argv[2];
   if (profile == "cycles")
      checkCycles(file);
   else
      checkMetadata(file, profile == "zlib" ? 104 : 0);
}
