#include "TFile.h"
#include "TTree.h"

void generate_jagged_integer_matrix() {
  TFile file("tests/fixtures/data/jagged_integer_matrix.root", "RECREATE");

  Int_t n = 0;
  Bool_t flags[8] = {false};
  Short_t deltas[8] = {0};
  ULong64_t ids[8] = {0};

  TTree tree("Events", "jagged integer matrix");
  tree.Branch("n", &n, "n/I");
  tree.Branch("flags", flags, "flags[n]/O");
  tree.Branch("deltas", deltas, "deltas[n]/S");
  tree.Branch("ids", ids, "ids[n]/l");

  const Int_t counts[4] = {0, 2, 1, 3};
  for (Int_t entry = 0; entry < 4; ++entry) {
    n = counts[entry];
    for (Int_t index = 0; index < n; ++index) {
      flags[index] = ((entry + index) % 2) == 0;
      deltas[index] = static_cast<Short_t>(entry * 10 - index - 1);
      ids[index] = 100000000000ULL + static_cast<ULong64_t>(entry * 100 + index);
    }
    tree.Fill();
  }

  tree.Write();
  file.Close();
}
