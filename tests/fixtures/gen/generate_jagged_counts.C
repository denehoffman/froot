#include "TFile.h"
#include "TTree.h"

void generate_jagged_counts() {
  TFile file("tests/fixtures/data/jagged_counts.root", "RECREATE");

  Int_t n = 0;
  Float_t values[8] = {0.0f};
  Int_t tags[8] = {0};

  TTree tree("Events", "count-leaf jagged branches");
  tree.Branch("n", &n, "n/I");
  tree.Branch("values", values, "values[n]/F");
  tree.Branch("tags", tags, "tags[n]/I");

  const Int_t counts[5] = {0, 1, 3, 2, 4};
  for (Int_t entry = 0; entry < 5; ++entry) {
    n = counts[entry];
    for (Int_t index = 0; index < n; ++index) {
      values[index] = 10.0f * static_cast<Float_t>(entry) + static_cast<Float_t>(index) + 0.25f;
      tags[index] = 100 * entry + index;
    }
    tree.Fill();
  }

  tree.Write();
  file.Close();
}
