#include <TFile.h>
#include <TTree.h>
#include <TROOT.h>
#include <cstdlib>
#undef NDEBUG
#include <cassert>

int main(int argc, char **argv) {
    assert(argc == 3 && gROOT->GetVersionInt() == std::atoi(argv[1]));
    const int version = gROOT->GetVersionInt();
    TFile file(argv[2], "RECREATE", "", version == 30505 || version == 51000 ? 1 : 0);
    assert(!file.IsZombie());
    TTree tree("events", "legacy autosave");
    int x, n;
    float a[5];
    tree.Branch("x", &x, "x/I", 256);
    tree.Branch("n", &n, "n/I");
    tree.Branch("a", a, "a[n]/F");

    for (int i = 0; i < 120; ++i) {
        x = 100 + i;
        n = i % 6;
        for (int j = 0; j < n; ++j) a[j] = 10 * i + j + 0.5f;
        assert(tree.Fill() >= 0);
    }
    tree.AutoSave();
}
