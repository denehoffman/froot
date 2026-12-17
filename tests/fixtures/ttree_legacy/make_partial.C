#include <TBranch.h>
#include <TFile.h>
#include <TTree.h>

void make_partial(const char *path) {
    TFile file(path, "RECREATE", "", 0);
    TTree events("events", "branches with different stored entry counts");
    Int_t id = 0;
    events.Branch("id", &id, "id/I");
    for (Int_t entry = 0; entry < 3; ++entry) {
        id = 20 + entry;
        events.Fill();
    }
    Double_t early_weight = 1.25;
    auto *weight = events.Branch("early_weight", &early_weight, "early_weight/D");
    weight->Fill();
    events.Write();
}
