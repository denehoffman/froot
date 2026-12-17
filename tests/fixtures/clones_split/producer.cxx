#include <TBranchElement.h>
#include <TClonesArray.h>
#include <TFile.h>
#include <TLeafElement.h>
#include <TLorentzVector.h>
#include <TTree.h>
#include <TROOT.h>
#include <stdexcept>
#include <TVector3.h>
#include <cmath>
#include <iostream>

void inspect(TBranch *branch, int depth = 0) {
  auto *e = dynamic_cast<TBranchElement *>(branch);
  std::cout << std::string(depth*2,' ') << branch->GetName();
  if (e) std::cout << " class=" << e->GetClassName() << " parent=" << e->GetParentName()
    << " clones=" << e->GetClonesName() << " v=" << e->GetClassVersion() << " cs=" << e->GetCheckSum()
    << " id=" << e->GetID() << " type=" << e->GetType() << " stream=" << e->GetStreamerType()
    << " max=" << e->GetMaximum() << " count=" << (e->GetBranchCount()?e->GetBranchCount()->GetName():"-")
    << " count2=" << (e->GetBranchCount2()?e->GetBranchCount2()->GetName():"-");
  std::cout << " offset=" << branch->GetOffset() << " offsets=" << branch->GetEntryOffsetLen()
            << " baskets=" << branch->GetWriteBasket() << '\n';
  for(int i=0;i<branch->GetWriteBasket();i++) std::cout << " basket " << branch->GetBasketSeek(i) << ' '
    << branch->GetBasketBytes()[i] << ' ' << branch->GetBasketEntry()[i] << ' ' << branch->GetBasketEntry()[i+1] << '\n';
  for (auto *leaf : *branch->GetListOfLeaves()) {
    auto *l = static_cast<TLeafElement *>(leaf);
    std::cout << " leaf " << l->GetName() << " length=" << l->GetLenStatic() << " width=" << l->GetLenType()
    << " offset=" << l->GetOffset() << " id=" << l->GetID() << " type=" << l->GetTypeName()
    << " range=" << l->IsRange() << " unsigned=" << l->IsUnsigned() << " count=" << (l->GetLeafCount()?l->GetLeafCount()->GetName():"-") << '\n';
  }
  for (auto *child : *branch->GetListOfBranches()) inspect(static_cast<TBranch*>(child),depth+1);
}

void require(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

constexpr int lengths[] = {0, 3, 1, 5, 0, 0, 4, 1, 0, 6, 2, 1};
double energy(double x, int row, int slot) { return row == 3 && slot == 0 ? -0.0 : x + 10.; }

void generate(const char *path) {
    TFile file(path, "RECREATE", "", 0);
    TTree tree("events", "");
    TClonesArray four("TLorentzVector"), three("TVector3");
    TClonesArray *p4 = &four, *v3 = &three;
    TLorentzVector::Class()->SetCanSplit(1);
    TVector3::Class()->SetCanSplit(1);
    auto *p4_branch = tree.Branch("p4s", &p4, 1024, 99);
    auto *v3_branch = tree.Branch("v3s", &v3, 1024, 99);
    require(p4_branch && v3_branch, "create split clones branches");
    int control = 0;
    tree.Branch("control", &control, "control/I", 1024);
    for (int row = 0; row < 12; ++row) {
        four.Clear("C");
        three.Clear("C");
        control = 4 * row - 7;
        for (int slot = 0; slot < lengths[row]; ++slot) {
            double x = 100 * row + slot + 0.25;
            auto *particle = new (four[slot]) TLorentzVector(x, -x, x + 0.5, energy(x, row, slot));
            auto *vector = new (three[slot]) TVector3(x + 50., -x - 50., x + 50.5);
            particle->SetUniqueID(1000 * row + slot);
            particle->SetBit(1u << 9);
            vector->SetUniqueID(50000 + 1000 * row + slot);
            vector->SetBit(1u << 8);
        }
        require(tree.Fill() > 0, "fill split clones event");
        if (row % 4 == 0) {
            require(tree.GetBranch("p4s.fP.fX")->FlushBaskets() >= 0, "flush momentum member");
        }
        if (row % 4 == 2) {
            require(tree.GetBranch("p4s.fE")->FlushBaskets() >= 0, "flush energy member");
            require(tree.GetBranch("v3s.fY")->FlushBaskets() >= 0, "flush vector member");
        }
        if (row == 3 || row == 5 || row == 8 || row == 11) tree.FlushBaskets();
    }
    require(tree.Write() > 0, "write split clones tree");
}

void verify_collection(TTree &tree, const char *name, const char *element,
                       int members, const char *unequal) {
    auto *master = dynamic_cast<TBranchElement *>(tree.GetBranch(name));
    require(master && std::string(master->GetClassName()) == "TClonesArray" &&
            master->GetClassVersion() == 4 && master->GetCheckSum() == 0xb6c0ca63u &&
            std::string(master->GetClonesName()) == element && master->GetType() == 3 &&
            master->GetMaximum() == 6 && master->GetListOfBranches()->GetEntriesFast() == members,
            "split count representation differs");
    auto *count_leaf = static_cast<TLeafElement *>(master->GetListOfLeaves()->At(0));
    for (auto *child : *master->GetListOfBranches()) {
        auto *item = dynamic_cast<TBranchElement *>(child);
        require(item && item->GetType() == 31 && item->GetBranchCount() == master &&
                !item->GetBranchCount2() && item->GetListOfLeaves()->GetEntriesFast() == 1 &&
                static_cast<TLeafElement *>(item->GetListOfLeaves()->At(0))->GetLeafCount() == count_leaf,
                "split member count link differs");
    }
    require(tree.GetBranch(unequal)->GetWriteBasket() > master->GetWriteBasket(),
            "expected unequal child basket boundaries");
    inspect(master);
}

void verify(const char *path) {
    TFile file(path, "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "split clones file did not reopen normally");
    auto *tree = file.Get<TTree>("events");
    require(tree && tree->GetEntries() == 12, "split clones event count differs");
    verify_collection(*tree, "p4s", "TLorentzVector", 8, "p4s.fP.fX");
    verify_collection(*tree, "v3s", "TVector3", 5, "v3s.fY");
    TClonesArray *p4 = nullptr, *v3 = nullptr;
    int control = 0;
    require(tree->SetBranchAddress("p4s", &p4) >= 0 && tree->SetBranchAddress("v3s", &v3) >= 0 &&
            tree->SetBranchAddress("control", &control) >= 0, "bind split clones");
    for (int row = 0; row < 12; ++row) {
        require(tree->GetEntry(row) > 0 && p4 && v3 && control == 4 * row - 7, "read split event");
        require(p4->GetEntriesFast() == lengths[row] && v3->GetEntriesFast() == lengths[row],
                "split collection extent differs");
        for (int slot = 0; slot < lengths[row]; ++slot) {
            double x = 100 * row + slot + 0.25;
            auto *particle = static_cast<TLorentzVector *>(p4->At(slot));
            auto *vector = static_cast<TVector3 *>(v3->At(slot));
            require(particle && particle->X() == x && particle->Y() == -x &&
                    particle->Z() == x + 0.5 && particle->E() == energy(x, row, slot) &&
                    std::signbit(particle->E()) == std::signbit(energy(x, row, slot)) &&
                    particle->GetUniqueID() == 1000u * row + slot && particle->TestBit(1u << 9),
                    "split particle differs");
            require(vector && vector->X() == x + 50. && vector->Y() == -x - 50. &&
                    vector->Z() == x + 50.5 && vector->GetUniqueID() == 50000u + 1000 * row + slot &&
                    vector->TestBit(1u << 8), "split vector differs");
        }
    }
    tree->ResetBranchAddresses();
    delete p4;
    delete v3;
}

int main(int argc, char **argv) {
    require(argc == 3 && std::string(gROOT->GetVersion()) == "6.40.04", "pinned ROOT required");
    if (std::string(argv[1]) == "generate") generate(argv[2]);
    else verify(argv[2]);
}
