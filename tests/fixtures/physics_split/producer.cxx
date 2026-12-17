#include <TBranchElement.h>
#include <TFile.h>
#include <TLeafElement.h>
#include <TLorentzVector.h>
#include <TROOT.h>
#include <TTree.h>
#include <TVector3.h>
#include <bit>
#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <string>

void check(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

void inspect(TBranch &branch, int depth = 0) {
    auto *element = dynamic_cast<TBranchElement *>(&branch);
    std::cout << std::string(depth * 2, ' ') << branch.GetName() << ' ' << branch.IsA()->GetName();
    if (element) {
        std::cout << ' ' << element->GetClassName() << ' ' << element->GetParentName()
                  << ' ' << element->GetClassVersion() << ' ' << element->GetCheckSum()
                  << ' ' << element->GetID() << ' ' << element->GetType()
                  << ' ' << element->GetStreamerType();
    }
    std::cout << " split=" << branch.GetSplitLevel() << " entries=" << branch.GetEntries()
              << " baskets=" << branch.GetWriteBasket() << " width=" << branch.GetEntryOffsetLen()
              << " leaves=" << branch.GetListOfLeaves()->GetEntriesFast() << '\n';
    for (int basket = 0; basket < branch.GetWriteBasket(); ++basket) {
        std::cout << std::string(depth * 2 + 2, ' ') << "basket " << branch.GetBasketSeek(basket)
                  << ' ' << branch.GetBasketBytes()[basket] << ' '
                  << branch.GetBasketEntry()[basket] << ' ' << branch.GetBasketEntry()[basket + 1] << '\n';
    }
    for (auto *leaf : *branch.GetListOfLeaves()) {
        auto *item = dynamic_cast<TLeafElement *>(leaf);
        if (item) std::cout << std::string(depth * 2 + 2, ' ') << "leaf " << item->GetName()
                            << ' ' << item->GetID() << ' ' << item->GetTypeName() << '\n';
    }
    for (auto *child : *branch.GetListOfBranches()) inspect(*static_cast<TBranch *>(child), depth + 1);
}

void verify_branch(TTree &tree, const char *name, const char *class_name, int version,
                   unsigned checksum, int id, int kind, int streamer, int children) {
    auto *branch = dynamic_cast<TBranchElement *>(tree.GetBranch(name));
    check(branch && std::string(branch->GetClassName()) == class_name &&
          branch->GetClassVersion() == version && branch->GetCheckSum() == checksum &&
          branch->GetID() == id && branch->GetType() == kind &&
          branch->GetStreamerType() == streamer && !branch->GetBranchCount() &&
          !branch->GetBranchCount2(), "split branch representation differs");
    check(branch->GetListOfBranches()->GetEntriesFast() == children &&
          branch->GetWriteBasket() == (children == 0 ? 3 : 0), "split dependencies differ");
}

double energy(int row) { return row == 3 ? -0.0 : 80.125 + row; }

int main(int argc, char **argv) {
    check(argc == 3 && std::string(gROOT->GetVersion()) == "6.40.04", "pinned ROOT required");
    if (std::string(argv[1]) == "generate") {
        TFile file(argv[2], "RECREATE", "", 0);
        TTree tree("events", "");
        TLorentzVector p4;
        TVector3 p3;
        // Request splitting and independently inspect the persisted layout below.
        TLorentzVector::Class()->SetCanSplit(1);
        TVector3::Class()->SetCanSplit(1);
        check(tree.Branch("p4.", &p4, 1024, 99), "four-vector branch");
        check(tree.Branch("p3.", &p3, 1024, 99), "three-vector branch");
        float unrelated[2] = {0, 0};
        tree.Branch("unrelated", unrelated, "unrelated[2]/F", 1024);
        int control = 0;
        tree.Branch("control", &control, "control/I", 1024);
        for (int row = 0; row < 9; ++row) {
            p4.SetPxPyPzE(row + 0.25, -row - 0.5, row + 50.75, energy(row));
            p4.SetUniqueID(700 + row);
            p4.SetBit(1u << 9);
            p3.SetXYZ(row + 100.25, -row - 100.5, row + 150.75);
            p3.SetUniqueID(900 + row);
            p3.SetBit(1u << 8);
            unrelated[0] = row;
            unrelated[1] = -row;
            control = 13 * row - 25;
            check(tree.Fill() > 0, "fill split event");
            if (row % 3 == 2) tree.FlushBaskets();
        }
        tree.Write();
        file.Close();
        return 0;
    }
    TFile file(argv[2], "READ");
    check(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
          "fixture did not reopen normally");
    auto *tree = file.Get<TTree>("events");
    check(tree && tree->GetEntries() == 9, "event count differs");
    verify_branch(*tree, "p4.", "TLorentzVector", 4, 0xe3dec1a1, -2, -1, -1, 3);
    verify_branch(*tree, "p4.TObject", "TLorentzVector", 4, 0xe3dec1a1, 0, 1, 66, 2);
    verify_branch(*tree, "p4.fP", "TLorentzVector", 4, 0xe3dec1a1, 1, 2, 61, 4);
    verify_branch(*tree, "p4.fP.fX", "TVector3", 3, 0xabb6be1e, 1, 0, 8, 0);
    verify_branch(*tree, "p4.fE", "TLorentzVector", 4, 0xe3dec1a1, 2, 0, 8, 0);
    verify_branch(*tree, "p3.", "TVector3", 3, 0xabb6be1e, -2, -1, -1, 4);
    verify_branch(*tree, "p3.TObject.fUniqueID", "TObject", 1, 0x901bc02d, 0, 0, 13, 0);
    verify_branch(*tree, "p3.TObject.fBits", "TObject", 1, 0x901bc02d, 1, 0, 15, 0);
    for (auto *branch : *tree->GetListOfBranches()) inspect(*static_cast<TBranch *>(branch));
    TLorentzVector *p4 = nullptr;
    TVector3 *p3 = nullptr;
    int control = 0;
    check(tree->SetBranchAddress("p4.", &p4) >= 0 && tree->SetBranchAddress("p3.", &p3) >= 0 &&
          tree->SetBranchAddress("control", &control) >= 0, "bind fixture branches");
    for (int row = 0; row < 9; ++row) {
        check(tree->GetEntry(row) > 0 && p4 && p3, "read split event");
        check(p4->Px() == row + 0.25 && p4->Py() == -row - 0.5 && p4->Pz() == row + 50.75 &&
              std::bit_cast<std::uint64_t>(p4->E()) == std::bit_cast<std::uint64_t>(energy(row)) &&
              p4->GetUniqueID() == 700u + row && p4->TestBit(1u << 9), "four-vector differs");
        check(p3->X() == row + 100.25 && p3->Y() == -row - 100.5 && p3->Z() == row + 150.75 &&
              p3->GetUniqueID() == 900u + row && p3->TestBit(1u << 8), "three-vector differs");
        check(control == 13 * row - 25, "control differs");
    }
    tree->ResetBranchAddresses();
    delete p4;
    delete p3;
}
