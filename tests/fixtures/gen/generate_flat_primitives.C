#include "TFile.h"
#include "TTree.h"

void generate_flat_primitives() {
  TFile file("tests/fixtures/data/flat_primitives.root", "RECREATE");

  Int_t i = 0;
  Float_t x = 0.0f;
  Double_t y = 0.0;
  Int_t arr[2] = {0, 0};

  TTree tree("Events", "flat primitives");
  tree.Branch("i", &i, "i/I");
  tree.Branch("x", &x, "x/F");
  tree.Branch("y", &y, "y/D");
  tree.Branch("arr", arr, "arr[2]/I");

  for (Int_t entry = 0; entry < 3; ++entry) {
    i = entry + 1;
    x = 0.5f + static_cast<Float_t>(entry);
    y = 10.0 + static_cast<Double_t>(entry);
    arr[0] = entry;
    arr[1] = entry + 10;
    tree.Fill();
  }

  tree.Write();
  file.Close();
}
