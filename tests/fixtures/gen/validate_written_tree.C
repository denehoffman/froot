#include "TFile.h"
#include "TSystem.h"
#include "TTree.h"

void validate_written_tree(const char* path) {
  TFile file(path, "READ");
  if (file.IsZombie()) {
    Error("validate_written_tree", "ROOT marked file as zombie");
    gSystem->Exit(2);
  }

  auto* tree = dynamic_cast<TTree*>(file.Get("Events"));
  if (!tree) {
    Error("validate_written_tree", "missing Events tree");
    gSystem->Exit(3);
  }

  if (tree->GetEntries() != 3) {
    Error("validate_written_tree", "expected 3 entries, got %lld", tree->GetEntries());
    gSystem->Exit(4);
  }

  Int_t run = 0;
  Double_t px = 0.0;
  Float_t cov[2] = {0.0f, 0.0f};
  tree->SetBranchAddress("run", &run);
  tree->SetBranchAddress("px", &px);
  tree->SetBranchAddress("cov", cov);

  const Int_t expected_run[3] = {1, 2, 3};
  const Double_t expected_px[3] = {1.5, 2.5, 3.5};
  const Float_t expected_cov[3][2] = {
      {1.0f, 0.0f},
      {2.0f, 0.5f},
      {3.0f, 1.0f},
  };

  for (Long64_t entry = 0; entry < 3; ++entry) {
    tree->GetEntry(entry);
    if (run != expected_run[entry]) {
      Error("validate_written_tree", "entry %lld run mismatch", entry);
      gSystem->Exit(5);
    }
    if (px != expected_px[entry]) {
      Error("validate_written_tree", "entry %lld px mismatch", entry);
      gSystem->Exit(6);
    }
    if (cov[0] != expected_cov[entry][0] || cov[1] != expected_cov[entry][1]) {
      Error("validate_written_tree", "entry %lld cov mismatch", entry);
      gSystem->Exit(7);
    }
  }

  gSystem->Exit(0);
}
