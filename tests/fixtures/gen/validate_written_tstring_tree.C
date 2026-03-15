#include "TError.h"
#include "TFile.h"
#include "TString.h"
#include "TTree.h"

void validate_written_tstring_tree(const char *path) {
  TFile file(path, "READ");
  if (file.IsZombie()) {
    Error("validate_written_tstring_tree", "failed to open %s", path);
    gSystem->Exit(2);
  }

  auto *tree = dynamic_cast<TTree *>(file.Get("Events"));
  if (tree == nullptr) {
    Error("validate_written_tstring_tree", "missing Events tree");
    gSystem->Exit(3);
  }

  Int_t id = -1;
  TString *label = nullptr;
  tree->SetBranchAddress("id", &id);
  tree->SetBranchAddress("label", &label);

  TString long_label;
  for (int i = 0; i < 300; ++i) {
    long_label += "L";
  }
  const TString expected[] = {
      "",
      "alpha",
      long_label,
      "omega value",
  };

  if (tree->GetEntries() != 4) {
    Error("validate_written_tstring_tree", "unexpected entry count");
    gSystem->Exit(4);
  }

  for (Long64_t entry = 0; entry < tree->GetEntries(); ++entry) {
    tree->GetEntry(entry);
    if (id != entry) {
      Error("validate_written_tstring_tree", "entry %lld id mismatch", entry);
      gSystem->Exit(5);
    }
    if (label == nullptr || *label != expected[entry]) {
      Error("validate_written_tstring_tree", "entry %lld label mismatch", entry);
      gSystem->Exit(6);
    }
  }
}
