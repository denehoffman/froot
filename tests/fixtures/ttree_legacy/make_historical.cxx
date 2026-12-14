#include <TClonesArray.h>
#include <TFile.h>
#include <TList.h>
#include <TLorentzVector.h>
#include <TMap.h>
#include <TObjString.h>
#include <TVector3.h>
#include <TH1D.h>
#include <TROOT.h>
#include <TTree.h>

#include <cassert>

int main(int argc, char **argv) {
    const int version = gROOT->GetVersionInt();
    assert(argc == 2 && (version == 53438 || version == 60806 || version == 61206));
    TFile output(argv[1], "RECREATE", "", 101);
    assert(!output.IsZombie());
    TLorentzVector beam;
    TVector3 vertex;
    TClonesArray tracks("TLorentzVector", 4);
    tracks.BypassStreamer(false);
    TLorentzVector *p4 = &beam;
    TVector3 *p3 = &vertex;
    TClonesArray *array = &tracks;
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
    events.Branch("Beam", "TLorentzVector", &p4, 2048, 0);
    events.Branch("Vertex", "TVector3", &p3, 2048, 0);
    events.Branch("Tracks", "TClonesArray", &array, 2048, 0);
    TMap *metadata = new TMap();
    metadata->SetOwnerKeyValue(true, true);
    metadata->SetName("NameToPIDMap");
    metadata->Add(new TObjString("beam"), new TObjString("22"));
    events.GetUserInfo()->Add(metadata);
    for (Int_t row = 0; row < 7; ++row) {
        event_id = (1ULL << 63) + row;
        count = row % 4;
        weight = row - 2.5;
        for (UInt_t element = 0; element < count; ++element)
            pid[element] = 10 * row + element;
        beam.SetPxPyPzE(row, -row, 2., 8. + row);
        vertex.SetXYZ(-0., 1., row - 2.);
        tracks.Clear("C");
        for (UInt_t i = 0; i < count; ++i)
            new (tracks[i]) TLorentzVector(row, i, 1., 10. + 2*row + i);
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
