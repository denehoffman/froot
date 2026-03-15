#include "TFile.h"
#include "TTree.h"
#include "TError.h"

#include <vector>

void validate_written_jagged_tree(const char *path) {
  TFile file(path, "READ");
  if (file.IsZombie()) {
    Error("validate_written_jagged_tree", "failed to open %s", path);
    gSystem->Exit(1);
  }

  TTree *tree = nullptr;
  file.GetObject("Events", tree);
  if (tree == nullptr) {
    Error("validate_written_jagged_tree", "missing Events tree");
    gSystem->Exit(1);
  }

  Int_t nvalues = 0;
  Double_t values[8] = {0.0};
  tree->SetBranchAddress("nvalues", &nvalues);
  tree->SetBranchAddress("values", values);

  const std::vector<std::vector<double>> expected = {
      {1.5, 2.5},
      {},
      {3.5, 4.5, 5.5},
  };

  if (tree->GetEntries() != static_cast<Long64_t>(expected.size())) {
    Error("validate_written_jagged_tree", "unexpected entry count");
    gSystem->Exit(1);
  }

  for (Long64_t entry = 0; entry < tree->GetEntries(); ++entry) {
    tree->GetEntry(entry);
    if (nvalues != static_cast<Int_t>(expected[entry].size())) {
      Error("validate_written_jagged_tree", "entry %lld count mismatch", entry);
      gSystem->Exit(1);
    }
    for (Int_t i = 0; i < nvalues; ++i) {
      if (values[i] != expected[entry][i]) {
        Error("validate_written_jagged_tree", "entry %lld item %d mismatch", entry, i);
        gSystem->Exit(1);
      }
    }
  }
}
