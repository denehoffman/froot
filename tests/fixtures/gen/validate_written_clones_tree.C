#include "TClonesArray.h"
#include "TError.h"
#include "TFile.h"
#include "TObject.h"
#include "TString.h"
#include "TSystem.h"
#include "TTree.h"

class WrittenTreeClone : public TObject {
 public:
  Int_t count = 0;
  Float_t weight = 0.0f;
  TString label;

  ClassDef(WrittenTreeClone, 1);
};

#ifdef __CLING__
#pragma link C++ class WrittenTreeClone+;
#endif

void validate_written_clones_tree(const char* path) {
  TFile file(path, "READ");
  if (file.IsZombie()) {
    Error("validate_written_clones_tree", "ROOT marked file as zombie");
    gSystem->Exit(2);
  }

  auto* tree = dynamic_cast<TTree*>(file.Get("Events"));
  if (!tree) {
    Error("validate_written_clones_tree", "missing Events tree");
    gSystem->Exit(3);
  }

  if (tree->GetEntries() != 2) {
    Error("validate_written_clones_tree", "expected 2 entries, got %lld", tree->GetEntries());
    gSystem->Exit(4);
  }

  Int_t event = 0;
  TClonesArray* clones = nullptr;
  tree->SetBranchAddress("event", &event);
  tree->SetBranchAddress("clones", &clones);

  const Int_t expected_event[2] = {1, 2};
  const Int_t expected_sizes[2] = {2, 1};
  const Int_t expected_count[2][2] = {{1, 2}, {3, 0}};
  const Float_t expected_weight[2][2] = {{1.5f, 2.5f}, {3.5f, 0.0f}};
  const char* expected_label[2][2] = {{"one", "two"}, {"three", ""}};

  for (Long64_t entry = 0; entry < 2; ++entry) {
    tree->GetEntry(entry);
    if (event != expected_event[entry]) {
      Error("validate_written_clones_tree", "entry %lld event mismatch", entry);
      gSystem->Exit(5);
    }
    if (!clones) {
      Error("validate_written_clones_tree", "entry %lld missing clones array", entry);
      gSystem->Exit(6);
    }
    if (clones->GetEntriesFast() != expected_sizes[entry]) {
      Error("validate_written_clones_tree", "entry %lld clones size mismatch", entry);
      gSystem->Exit(7);
    }
    for (Int_t i = 0; i < expected_sizes[entry]; ++i) {
      auto* item = static_cast<WrittenTreeClone*>(clones->At(i));
      if (!item) {
        Error("validate_written_clones_tree", "entry %lld item %d missing", entry, i);
        gSystem->Exit(8);
      }
      if (item->count != expected_count[entry][i] ||
          item->weight != expected_weight[entry][i] ||
          item->label != expected_label[entry][i]) {
        Error("validate_written_clones_tree", "entry %lld item %d mismatch", entry, i);
        gSystem->Exit(9);
      }
    }
  }

  gSystem->Exit(0);
}
