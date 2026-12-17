#include <TFile.h>
#include <TLeaf.h>
#include <TROOT.h>
#include <TTree.h>
#undef NDEBUG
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
    {
        TFile file((prefix + "amptools-columns.root").c_str());
        auto *tree = file.Get<TTree>("kin");
        assert(tree && tree->GetEntries() == 4);
        auto *count = tree->GetLeaf("NumFinalState");
        assert(count && std::string(count->GetTypeName()) == "Int_t");
        for (auto name : {"E_FinalState", "Px_FinalState", "Py_FinalState", "Pz_FinalState"}) {
            auto *leaf = tree->GetLeaf(name);
            assert(leaf && leaf->GetLeafCount() == count);
            assert(std::string(leaf->GetTypeName()) == "Float_t");
        }
        for (auto name : {"E_Beam", "Px_Beam", "Py_Beam", "Pz_Beam", "Weight"}) {
            auto *leaf = tree->GetLeaf(name);
            assert(leaf && !leaf->GetLeafCount() && std::string(leaf->GetTypeName()) == "Float_t");
        }
        for (int row = 0; row < 4; ++row) {
            assert(tree->GetEntry(row) > 0 && count->GetValue() == 2);
            assert(tree->GetLeaf("E_Beam")->GetValue() == 8 + row % 2);
            assert(tree->GetLeaf("Weight")->GetValue() == (row % 2 ? 1.25 : -0.5));
            auto *energy = tree->GetLeaf("E_FinalState");
            assert(energy->GetLen() == 2);
            assert(energy->GetValue(0) == 3 + 2 * (row % 2));
            assert(energy->GetValue(1) == 4 + 2 * (row % 2));
        }
    }
    {
        TFile file((prefix + "unsigned-skim.root").c_str());
        auto *tree = file.Get<TTree>("events");
        assert(tree && tree->GetEntries() == 3);
        auto *count = tree->GetLeaf("NumBeam");
        auto *pids = tree->GetLeaf("Beam__PID");
        assert(count && pids && pids->GetLeafCount() == count);
        assert(std::string(count->GetTypeName()) == "UInt_t");
        assert(std::string(pids->GetTypeName()) == "Int_t");
        for (int row = 0; row < 3; ++row) {
            const int expected[] = {0, 2, 3};
            assert(tree->GetEntry(row) > 0);
            assert(count->GetValue() == expected[row] && pids->GetLen() == expected[row]);
            for (int i = 0; i < expected[row]; ++i)
                assert(pids->GetValue(i) == 10 * expected[row] + i);
        }
    }
    {
        TFile file((prefix + "scalar-columns.root").c_str());
        auto *empty = file.Get<TTree>("empty");
        auto *table = file.Get<TTree>("analysis/events");
        assert(empty && empty->GetEntries() == 0 && table && table->GetEntries() == 6);
        for (auto *tree : {empty, table}) {
            auto *branches = tree->GetListOfBranches();
            assert(branches->GetEntries() == 3);
            assert(std::string(branches->At(0)->GetName()) == "event_id");
            assert(std::string(branches->At(1)->GetName()) == "energy");
            assert(std::string(branches->At(2)->GetName()) == "weight");
            assert(std::string(tree->GetLeaf("event_id")->GetTypeName()) == "ULong64_t");
            assert(std::string(tree->GetLeaf("energy")->GetTypeName()) == "Float_t");
            assert(std::string(tree->GetLeaf("weight")->GetTypeName()) == "Double_t");
        }
        ULong64_t event_id;
        Float_t energy;
        Double_t weight;
        assert(table->SetBranchAddress("event_id", &event_id) == 0);
        assert(table->SetBranchAddress("energy", &energy) == 0);
        assert(table->SetBranchAddress("weight", &weight) == 0);
        for (int row = 0; row < 6; ++row) {
            assert(table->GetEntry(row) > 0);
            assert(event_id == (1ULL << 63) + row);
            assert(energy == row + 1);
            assert(weight == (row % 2 ? 1 : -1) * (row + 1));
        }
    }
}
