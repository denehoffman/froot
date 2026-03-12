#include "TFile.h"
#include "TString.h"
#include "TTree.h"

void generate_tstring() {
  TFile file("tests/fixtures/data/tstring.root", "RECREATE");

  Int_t id = 0;
  TString label;
  TString long_label;
  for (int i = 0; i < 300; ++i) {
    long_label += "L";
  }
  const TString values[] = {
      "",
      "alpha",
      long_label,
      "omega value",
  };

  TTree tree("Events", "TString branches");
  tree.Branch("id", &id, "id/I");
  tree.Branch("label", &label);

  for (Int_t entry = 0; entry < 4; ++entry) {
    id = entry;
    label = values[entry];
    tree.Fill();
  }

  tree.Write();
  file.Close();
}
