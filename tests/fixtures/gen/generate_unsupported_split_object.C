#include "TFile.h"
#include "TTree.h"

class DemoSplit {
 public:
  Int_t a = 0;
  Float_t b = 0.0f;
};

void generate_unsupported_split_object() {
  TFile file("tests/fixtures/data/unsupported_split_object.root", "RECREATE");

  DemoSplit value;
  TTree tree("Events", "unsupported split object layout");
  tree.Branch("value", "DemoSplit", &value, 32000, 1);

  for (Int_t entry = 0; entry < 3; ++entry) {
    value.a = entry + 1;
    value.b = 0.5f + static_cast<Float_t>(entry);
    tree.Fill();
  }

  tree.Write();
  file.Close();
}
