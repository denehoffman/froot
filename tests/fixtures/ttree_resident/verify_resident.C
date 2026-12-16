#include <TFile.h>
#include <TClonesArray.h>
#include <TVector3.h>
#include <vector>
#include <TROOT.h>
#include <TTree.h>
#include <string>
#undef NDEBUG
#include <cassert>

static void check_rows(const std::string &path, int count, int stride) {
    TFile file(path.c_str());
    assert(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
    auto *tree = file.Get<TTree>("events");
    assert(tree && tree->GetEntries() == count);
    int x, n;
    float a[5];
    assert(tree->SetBranchAddress("x", &x) >= 0);
    assert(tree->SetBranchAddress("n", &n) >= 0);
    assert(tree->SetBranchAddress("a", a) >= 0);
    std::vector<double> weights;
    auto *values = &weights;
    TClonesArray tracks("TVector3");
    auto *points = &tracks;
    const bool collections = count == 240 || stride == 7;
    if (collections) {
        assert(tree->SetBranchAddress("weights", &values) == 0);
        assert(tree->SetBranchAddress("tracks", &points) == 0);
        tree->GetBranch("tracks")->SetAutoDelete(false);
    }
    for (int i = 0; i < tree->GetEntries(); ++i) {
        assert(tree->GetEntry(i) > 0);
        int source = stride * i;
        assert(x == 100 + source && n == source % 6);
        if (collections) {
            assert(int(values->size()) == n);
            assert(points->GetEntriesFast() == n);
        }
        for (int j = 0; j < n; ++j) {
            assert(a[j] == 10 * source + j + 0.5f);
            if (collections) {
                assert(values->at(j) == a[j]);
                auto *v = dynamic_cast<TVector3 *>(points->At(j));
                assert(v && v->X() == source && v->Y() == j && v->Z() == a[j]);
            }
        }
    }
    tree->ResetBranchAddresses();
}

void verify_resident(const char *directory) {
    assert(gROOT->GetVersionInt() == 64004);
    const std::string fixtures = "tests/fixtures/ttree_resident/";
    for (const char *name : {"auto305.root", "auto400.root", "auto404.root",
                             "auto510.root", "auto522.root"}) {
        check_rows(fixtures + name, 120, 1);
    }
    check_rows(fixtures + "autosave.root", 12, 1);
    check_rows(fixtures + "detached.root", 240, 1);
    check_rows(std::string(directory) + "/resident-skim.root", 35, 7);
}
