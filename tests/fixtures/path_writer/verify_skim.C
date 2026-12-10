#include <TFile.h>
#include <TLeaf.h>
#include <TROOT.h>
#include <TTree.h>
#include <cassert>
#include <string>

void verify_skim(const char *directory) {
    assert(gROOT->GetVersionInt() == 64004);
    const std::string prefix = std::string(directory) + "/";
    {
        TFile file((prefix + "skim.root").c_str());
        auto *tree = file.Get<TTree>("events");
        assert(tree && tree->GetEntries() == 2);
        auto *x = tree->GetLeaf("x");
        auto *y = tree->GetLeaf("y");
        assert(x && std::string(x->GetTypeName()) == "Int_t");
        assert(y && std::string(y->GetTypeName()) == "Double_t");
        assert(tree->GetEntry(0) > 0 && x->GetValue() == 1529 && y->GetValue() == 513.25);
        assert(tree->GetEntry(1) > 0 && x->GetValue() == -10 && y->GetValue() == 0.25);
    }
    for (const bool empty : {false, true}) {
        TFile file((prefix + (empty ? "counted-empty.root" : "counted-skim.root")).c_str());
        auto *tree = file.Get<TTree>("events");
        assert(tree && tree->GetEntries() == (empty ? 0 : 4));
        auto *count = tree->GetLeaf("n");
        auto *ids = tree->GetLeaf("ids");
        auto *pairs = tree->GetLeaf("pairs");
        assert(count && ids && pairs);
        assert(ids->GetLeafCount() == count && pairs->GetLeafCount() == count);
        assert(pairs->GetLenStatic() == 2 && count->GetMaximum() == (empty ? 0 : 7));
        if (empty)
            continue;
        const int entries[] = {0, 2, 5, 8};
        const int counts[] = {0, 6, 7, 0};
        for (int row = 0; row < 4; ++row) {
            assert(tree->GetEntry(row) > 0);
            assert(count->GetValue() == counts[row]);
            assert(ids->GetLen() == counts[row] && pairs->GetLen() == 2 * counts[row]);
            for (int i = 0; i < counts[row]; ++i) {
                assert(ids->GetValue(i) == 100 * entries[row] + i);
                assert(pairs->GetValue(2 * i) == entries[row] + 0.5 * i);
                assert(pairs->GetValue(2 * i + 1) == -entries[row] - 0.25 * i);
            }
        }
    }
}
