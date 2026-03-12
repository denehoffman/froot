#include "TFile.h"
#include "TTree.h"

void generate_nested_paths() {
  TFile file("tests/fixtures/data/nested_paths.root", "RECREATE");

  Float_t jets_pt = 0.0f;
  Float_t tracks_pt = 0.0f;
  Float_t jets_eta = 0.0f;
  Float_t tracks_eta = 0.0f;
  Float_t calo_energy = 0.0f;

  TTree tree("Events", "nested branch path names");
  tree.Branch("jets.pt", &jets_pt, "pt/F");
  tree.Branch("tracks.pt", &tracks_pt, "pt/F");
  tree.Branch("jets.eta", &jets_eta, "eta/F");
  tree.Branch("tracks.eta", &tracks_eta, "eta/F");
  tree.Branch("calo.energy", &calo_energy, "energy/F");

  for (Int_t entry = 0; entry < 3; ++entry) {
    jets_pt = 100.0f + static_cast<Float_t>(entry);
    tracks_pt = 200.0f + static_cast<Float_t>(entry);
    jets_eta = 1.0f + 0.1f * static_cast<Float_t>(entry);
    tracks_eta = 2.0f + 0.1f * static_cast<Float_t>(entry);
    calo_energy = 1000.0f + 10.0f * static_cast<Float_t>(entry);
    tree.Fill();
  }

  tree.Write();
  file.Close();
}
