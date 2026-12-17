#include <TFile.h>
#include <TTree.h>

void make_unsigned_counted(const char *path) {
    TFile file(path, "RECREATE", "", 0);
    TTree events("events", "GlueX-style counted leaf");
    events.SetAutoFlush(2);
    UInt_t count;
    Int_t pid[3];
    events.Branch("NumBeam", &count, "NumBeam/i");
    events.Branch("Beam__PID", pid, "Beam__PID[NumBeam]/I");
    for (Int_t entry = 0; entry < 5; ++entry) {
        count = entry % 4;
        for (UInt_t i = 0; i < count; ++i)
            pid[i] = 10 * entry + i;
        events.Fill();
    }
    events.Write();
}
