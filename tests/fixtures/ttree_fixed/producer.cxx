#include <TFile.h>
#include <TLeaf.h>
#include <TROOT.h>
#include <TStreamerInfo.h>
#include <TTree.h>
#include <cassert>
#include <iostream>
#include <memory>
#include <set>
#include <string_view>
#include <vector>

struct Packet {
    Double_t energy;
    UInt_t tag;
    UShort_t bins[2][2];
};

void generate(const char *filename) {
    TFile file(filename, "RECREATE", "", 0);
    TTree tree("events", "events");
    Int_t matrix[2][3];
    Bool_t single[1];
    Packet packet;
    Int_t n = 2;
    Int_t counted[2] = {5, 9};
    tree.Branch("matrix", matrix, "matrix[2][3]/I");
    tree.Branch("single", single, "single[1]/O");
    tree.Branch("packet", &packet, "energy/D:tag/i:bins[2][2]/s");
    tree.Branch("n", &n, "n/I");
    tree.Branch("counted", counted, "counted[n]/I");
    for (int row = 0; row < 39; ++row) {
        for (int i = 0; i < 2; ++i) {
            for (int j = 0; j < 3; ++j) {
                matrix[i][j] = row * 100 + i * 10 + j;
            }
        }
        single[0] = row % 2;
        packet.energy = row * 0.25 - 3;
        packet.tag = 4000000000u + row;
        for (int i = 0; i < 2; ++i) {
            for (int j = 0; j < 2; ++j) {
                packet.bins[i][j] = 50000 + row * 4 + i * 2 + j;
            }
        }
        tree.Fill();
        if (row == 9 || row == 22) {
            tree.FlushBaskets();
        }
    }
    tree.Write();
}


void verify(const char *filename, std::string_view selection) {
    TFile file(filename, "READ");
    assert(!file.IsZombie());
    auto *tree = file.Get<TTree>("events");
    assert(tree != nullptr && tree->GetEntries() == 39);
    std::set<std::string_view> classes;
    for (const char *name : {"matrix", "single", "packet"}) {
        if (!selection.empty() && selection != name) continue;
        auto *branch = tree->GetBranch(name);
        assert(branch != nullptr && branch->GetEntries() == tree->GetEntries());
        std::cout << "branch " << name << ' ' << branch->GetTitle() << '\n';
        std::vector<TLeaf *> leaves;
        for (auto *object : *branch->GetListOfLeaves()) {
            auto *leaf = static_cast<TLeaf *>(object);
            assert(leaf->GetLeafCount() == nullptr && leaf->GetBranch() == branch);
            leaves.push_back(leaf);
            classes.insert(leaf->ClassName());
            std::cout << "leaf " << name << ' ' << leaf->GetName() << ' ' << leaf->GetTitle()
                      << ' ' << leaf->ClassName() << ' ' << leaf->GetTypeName()
                      << ' ' << leaf->GetLenStatic() << ' ' << leaf->GetLenType()
                      << ' ' << leaf->GetOffset() << ' ' << leaf->IsUnsigned() << '\n';
        }
        const auto *starts = branch->GetBasketEntry();
        const auto *sizes = branch->GetBasketBytes();
        for (int i = 0; i < branch->GetWriteBasket(); ++i) {
            std::cout << "basket " << name << ' ' << branch->GetBasketSeek(i) << ' '
                      << sizes[i] << ' ' << starts[i] << ' ' << starts[i + 1] << '\n';
        }
        for (Long64_t row = 0; row < tree->GetEntries(); ++row) {
            assert(branch->GetEntry(row) > 0);
            std::cout << "row " << name << ' ' << row;
            for (auto *leaf : leaves) {
                for (int i = 0; i < leaf->GetLenStatic(); ++i) {
                    std::cout << ' ' << leaf->GetValue(i);
                }
            }
            std::cout << '\n';
        }
    }
    std::unique_ptr<TList> infos(file.GetStreamerInfoList());
    for (const auto name : classes) {
        auto *info = dynamic_cast<TStreamerInfo *>(infos->FindObject(name.data()));
        assert(info != nullptr);
        std::cout << "class " << name << ' ' << info->GetClassVersion() << ' ' << info->GetCheckSum() << '\n';
    }
}

int main(int argc, char **argv) {
    assert(gROOT->GetVersionInt() == 64004);
    assert(argc >= 3);
    std::cout.precision(17);
    const std::string_view mode = argv[1];
    if (mode == "generate") {
        assert(argc == 3);
        generate(argv[2]);
    } else {
        assert(mode == "verify" && (argc == 3 || argc == 4));
        verify(argv[2], argc == 4 ? argv[3] : "");
    }
}
