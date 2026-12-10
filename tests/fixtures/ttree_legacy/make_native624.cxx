#include <TFile.h>
#include <TH1D.h>
#include <TROOT.h>
#include <TTree.h>

#include <cassert>

int main(int argc, char **argv) {
    assert(argc == 2 && gROOT->GetVersionInt() == 62404);
    TFile output(argv[1], "RECREATE", "", 101);
    assert(!output.IsZombie());
    TTree events("events", "historical GlueX-like counted arrays");
    events.SetAutoFlush(3);
    ULong64_t event_id;
    UInt_t count;
    Int_t pid[3];
    Double_t weight;
    events.Branch("EventNumber", &event_id, "EventNumber/l");
    events.Branch("NumBeam", &count, "NumBeam/i");
    events.Branch("Beam__PID", pid, "Beam__PID[NumBeam]/I");
    events.Branch("Weight", &weight, "Weight/D");
    for (Int_t row = 0; row < 7; ++row) {
        event_id = (1ULL << 63) + row;
        count = row % 4;
        weight = row - 2.5;
        for (UInt_t element = 0; element < count; ++element)
            pid[element] = 10 * row + element;
        assert(events.Fill() > 0);
    }
    assert(events.Write() > 0);

    const double edges[] = {-2.0, 0.0, 3.0, 7.0};
    TH1D histogram("polarization", "historical weighted histogram", 3, edges);
    histogram.Sumw2();
    histogram.GetXaxis()->SetTitle("energy");
    histogram.Fill(-3., 0.5);
    histogram.Fill(-1., 1.0);
    histogram.Fill(1., 2.0);
    histogram.Fill(4., 3.0);
    histogram.Fill(8., 4.0);
    assert(histogram.Write() > 0);
}
