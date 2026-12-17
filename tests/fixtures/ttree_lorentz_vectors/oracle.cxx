#include "PhysicsVector.h"
#include <TBranchElement.h>
#include <TFile.h>
#include <TKey.h>
#include <TLeaf.h>
#include <TStreamerInfo.h>
#include <TTree.h>

#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>

namespace {
using Vector = std::vector<TLorentzVector>;
constexpr int lengths[] = {0, 2, 1, 0, 3, 1, 0, 2};

void check(bool condition, const char *message)
{
   if (!condition)
      throw std::runtime_error(message);
}

void fill(Vector &values, int row)
{
   values.clear();
   for (int index = 0; index < lengths[row]; ++index) {
      const auto value = 10 * row + index;
      values.emplace_back(value + 0.25, -value - 0.5, value + 1.5, value + 4.75);
      values.back().SetUniqueID(100 + value);
   }
}

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=lorentz.root").c_str(), "RECREATE", "", 0);
   check(!file.IsZombie(), "could not create fixture");
   TTree tree("events", "events");
   Vector values;
   int event = 0;
   check(tree.Branch("p4_zero", &values, 1024, 0), "could not create objectwise branch");
   check(tree.Branch("p4_default", &values, 1024, 99), "could not create default branch");
   tree.Branch("event", &event, "event/I");
   for (; event < 8; ++event) {
      fill(values, event);
      tree.Fill();
      if (event == 2 || event == 5)
         tree.FlushBaskets();
   }
   tree.Write();
   file.WriteObject(&values, "vectors");
}

void verify_values(const Vector &values, int row)
{
   check(values.size() == static_cast<unsigned>(lengths[row]), "incorrect collection count");
   for (std::size_t index = 0; index < values.size(); ++index) {
      const auto &item = values[index];
      const int value = 10 * row + static_cast<int>(index);
      check(item.X() == value + 0.25 && item.Y() == -value - 0.5 && item.Z() == value + 1.5 &&
            item.E() == value + 4.75 && item.GetUniqueID() == 100u + value, "incorrect vector element");
      check(item.Vect().GetUniqueID() == 0, "incorrect nested base");
   }
}

void verify_branch(TTree &tree, const char *name, int split)
{
   auto *branch = dynamic_cast<TBranchElement *>(tree.GetBranch(name));
   check(branch && tree.GetEntries() == 8 && branch->GetEntries() == 8, "incorrect event count");
   check(std::string(branch->GetClassName()) == "vector<TLorentzVector>" &&
         branch->GetClassVersion() == 6 && branch->GetCheckSum() == 1974203876 &&
         branch->GetType() == 0 && branch->GetStreamerType() == -1 && branch->GetID() == -1 &&
         branch->GetSplitLevel() == split && branch->GetListOfBranches()->GetEntries() == 0,
         "incorrect physical vector branch");
   auto *leaf = static_cast<TLeaf *>(branch->GetListOfLeaves()->At(0));
   check(branch->GetListOfLeaves()->GetEntries() == 1 && std::string(leaf->ClassName()) == "TLeafElement" &&
         leaf->GetLeafCount() == nullptr, "incorrect vector leaf");
   auto values = std::make_unique<Vector>();
   auto *address = values.get();
   check(tree.SetBranchAddress(name, &address) == 0, "could not bind vector branch");
   for (int row = 0; row < 8; ++row) {
      check(branch->GetEntry(row) > 0, "could not read vector branch entry");
      verify_values(*address, row);
   }
   tree.ResetBranchAddresses();
   std::cout << "branch " << name << " split-request " << split << " baskets";
   for (int i = 0; i < branch->GetWriteBasket(); ++i)
      std::cout << ' ' << branch->GetBasketEntry()[i] << ':' << branch->GetBasketEntry()[i + 1];
   std::cout << '\n';
}

void verify(const char *path, std::string mode)
{
   TFile file(path, "READ");
   check(!file.IsZombie() && !file.TestBit(TFile::kRecovered), "incomplete vector file");
   if (mode != "object") {
      auto *tree = file.Get<TTree>("events");
      check(tree, "missing event tree");
      if (mode == "tree")
         verify_branch(*tree, "p4", 0);
      else {
         verify_branch(*tree, "p4_zero", 0);
         verify_branch(*tree, "p4_default", 99);
      }
   }
   if (mode != "tree") {
      auto *key = file.GetKey("vectors");
      check(key && std::string(key->GetClassName()) == "vector<TLorentzVector>", "incorrect standalone key");
      std::unique_ptr<Vector> values(file.Get<Vector>("vectors"));
      check(bool(values), "could not read standalone vector");
      verify_values(*values, 7);
      std::cout << "object vectors " << values->size() << '\n';
   }
   for (const auto *entry : *file.GetStreamerInfoList()) {
      const auto *info = dynamic_cast<const TStreamerInfo *>(entry);
      if (!info)
         continue;
      const std::string name = info->GetName();
      if (name == "TLorentzVector" || name == "TVector3" || name == "TObject")
         std::cout << "class " << name << ' ' << info->GetClassVersion() << ' ' << info->GetCheckSum() << '\n';
   }
}
}

int main(int argc, char **argv)
{
   if (argc != 3)
      return 2;
   const std::string mode = argv[1];
   if (mode != "generate" && mode != "producer" && mode != "object" && mode != "tree")
      return 2;
   if (mode == "generate")
      generate(argv[2]);
   verify(argv[2], mode);
}
