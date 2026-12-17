#include <TBranch.h>
#include <TClonesArray.h>
#include <TVector3.h>
#include <vector>
#include <TFile.h>
#include <TROOT.h>
#include <TTree.h>
#undef NDEBUG
#include <cassert>

// Force an explicit table on a scalar as used by other ROOT writers.
// SetEntryOffsetLen only changes the size of an existing table. Keep
// TBranch's own dictionary and streamer for this test.
struct OffsetCounter : TBranch {
    OffsetCounter(TTree &tree, int &n) : TBranch(&tree, "n", &n, "n/I") {
        fEntryOffsetLen = 32;
        tree.GetListOfBranches()->Add(this);
    }
};

// AutoSave keeps the final basket in the branch. A detached tree also keeps
// its earlier completed baskets there, even after fWriteBasket advances.
void produce(const char *path, bool detached) {
    TFile file(path, "RECREATE", "", detached ? 1 : 0);
    TTree tree("events", "resident baskets");
    if (detached) tree.SetDirectory(nullptr);
    tree.SetAutoFlush(0);
    tree.SetAutoSave(0);
    int x, n;
    float a[5];
    auto *scalar = tree.Branch("x", &x, "x/I", 256);
    if (detached)
        tree.Branch("n", &n, "n/I");
    else
        new OffsetCounter(tree, n);
    tree.Branch("a", a, "a[n]/F", detached ? 512 : 32000);

    std::vector<double> weights;
    TClonesArray tracks("TVector3", 5);
    tracks.BypassStreamer(false);
    auto *ptr = &tracks;
    if (detached) {
        tree.Branch("weights", &weights, 4096, 0);
        tree.Branch("tracks", "TClonesArray", &ptr, 4096, 0);
    }
    for (int i = 0; i < (detached ? 240 : 12); ++i) {
        x = 100 + i;
        n = i % 6;
        for (int j = 0; j < n; ++j) a[j] = 10 * i + j + 0.5f;
        if (detached) {
            weights.assign(a, a + n);
            tracks.Clear();
            for (int j = 0; j < n; ++j)
                new (tracks[j]) TVector3(i, j, a[j]);
        }
        assert(tree.Fill() >= 0);
        if (!detached && (i == 2 || i == 6)) assert(scalar->FlushBaskets() > 0);
    }
    if (detached) {
        // A detached tree cannot register the element dictionary while
        // filling. Persist a separate vector to include its StreamerInfo.
        TVector3 origin;
        assert(file.WriteObject(&origin, "origin") > 0);
        assert(file.WriteObject(&tree, "events") > 0);
    } else {
        assert(tree.AutoSave("SaveSelf") > 0);
    }
}

int main() {
    assert(gROOT->GetVersionInt() == 64004);
    produce("autosave.root", false);
    produce("detached.root", true);
}
