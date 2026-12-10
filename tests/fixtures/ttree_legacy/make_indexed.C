#include <TFile.h>
#include <TTree.h>

void make_indexed(const char *path) {
    TFile file(path, "RECREATE", "", 0);
    TTree events("events", "positional reads with a stored index");
    Int_t id = 0;
    Double_t weight = 0;
    events.Branch("id", &id, "id/I");
    events.Branch("weight", &weight, "weight/D");
    for (Int_t entry = 0; entry < 5; ++entry) {
        id = 20 - entry;
        weight = entry - 2.5;
        events.Fill();
    }
    events.BuildIndex("id");
    events.Write();
}
