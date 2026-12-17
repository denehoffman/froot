#include <TFile.h>
#include <TLeaf.h>
#include <TStreamerInfo.h>
#include <TTree.h>
#include <TROOT.h>
#include <cassert>
#include <iostream>
#include <memory>
#include <string_view>

void generate(const char *filename) {
    TFile file(filename, "RECREATE", "", 0);
    TTree tree("events", "events");
    Int_t n;
    Int_t ids[8];
    Float_t pairs[8][2];
    auto *count = tree.Branch("n", &n, "n/I");
    auto *id = tree.Branch("ids", ids, "ids[n]/I");
    auto *pair = tree.Branch("pairs", pairs, "pairs[n][2]/F");
    assert(count && id && pair);
    for (Int_t entry = 0; entry < 23; ++entry) {
        n = entry < 2 ? 0 : (entry * 3) % 8;
        for (Int_t i = 0; i < n; ++i) {
            ids[i] = 100 * entry + i;
            pairs[i][0] = entry + 0.5 * i;
            pairs[i][1] = -entry - 0.25 * i;
        }
        tree.Fill();
        if (entry % 5 == 4) assert(count->FlushBaskets() >= 0);
        if (entry == 1 || entry % 7 == 6) assert(id->FlushBaskets() >= 0);
        if (entry % 4 == 3) assert(pair->FlushBaskets() >= 0);
    }
    tree.Write();
}

void verify(const char *filename) {
    TFile file(filename, "READ");
    assert(!file.IsZombie());
    auto *tree = file.Get<TTree>("events");
    assert(tree != nullptr && tree->GetEntries() == 23);
    auto *counter = tree->GetLeaf("n");
    auto *ids = tree->GetLeaf("ids");
    auto *pairs = tree->GetLeaf("pairs");
    assert(counter && ids && pairs && ids->GetLeafCount() == counter && pairs->GetLeafCount() == counter);
    assert(counter->GetLeafCount() == nullptr && counter->GetMaximum() == 7);
    for (auto *leaf : {counter, ids, pairs}) {
        auto *branch = leaf->GetBranch();
        assert(branch && branch->GetEntries() == tree->GetEntries());
        assert(branch->GetListOfLeaves()->GetEntries() == 1);
        std::cout << "leaf " << branch->GetName() << ' ' << branch->GetTitle() << ' '
                  << leaf->GetName() << ' ' << leaf->GetTitle() << ' ' << leaf->ClassName() << ' '
                  << leaf->GetTypeName() << ' ' << leaf->GetLenStatic() << ' ' << leaf->GetLenType() << ' '
                  << (leaf->GetLeafCount() ? leaf->GetLeafCount()->GetName() : "-") << '\n';
        const auto *starts = branch->GetBasketEntry();
        const auto *sizes = branch->GetBasketBytes();
        for (int i = 0; i < branch->GetWriteBasket(); ++i) {
            std::cout << "basket " << branch->GetName() << ' ' << branch->GetBasketSeek(i)
                      << ' ' << sizes[i] << ' ' << starts[i] << ' ' << starts[i + 1] << '\n';
        }
    }
    for (Long64_t entry = 0; entry < tree->GetEntries(); ++entry) {
        assert(tree->GetEntry(entry) > 0);
        const auto n = static_cast<int>(counter->GetValue());
        assert(ids->GetLen() == n && pairs->GetLen() == n * 2);
        std::cout << "entry " << entry << ' ' << n;
        for (int i = 0; i < n; ++i) std::cout << ' ' << ids->GetValue(i);
        for (int i = 0; i < n * 2; ++i) std::cout << ' ' << pairs->GetValue(i);
        std::cout << '\n';
    }
    std::unique_ptr<TList> infos(file.GetStreamerInfoList());
    for (const auto *name : {"TLeafI", "TLeafF"}) {
        auto *info = dynamic_cast<TStreamerInfo *>(infos->FindObject(name));
        assert(info != nullptr);
        std::cout << "class " << name << ' ' << info->GetClassVersion() << ' ' << info->GetCheckSum() << '\n';
    }
}

int main(int argc, char **argv) {
    assert(argc == 3 && gROOT->GetVersionInt() == 64004);
    const std::string_view mode = argv[1];
    if (mode == "generate") {
        generate(argv[2]);
    } else {
        assert(mode == "verify");
        verify(argv[2]);
    }
}
