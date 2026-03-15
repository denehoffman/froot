#include "TFile.h"
#include "TError.h"
#include "TString.h"
#include "TSystem.h"
#include "TTree.h"

class WrittenTreeObject {
 public:
  Double_t pt = 0.0;
  Double_t eta = 0.0;
  Double_t coords[2] = {0.0, 0.0};
  TString label;

  ClassDefNV(WrittenTreeObject, 1);
};

#ifdef __CLING__
#pragma link C++ class WrittenTreeObject+;
#endif

void validate_written_object_tree(const char* path) {
  TFile file(path, "READ");
  if (file.IsZombie()) {
    Error("validate_written_object_tree", "ROOT marked file as zombie");
    gSystem->Exit(2);
  }

  auto* tree = dynamic_cast<TTree*>(file.Get("Events"));
  if (!tree) {
    Error("validate_written_object_tree", "missing Events tree");
    gSystem->Exit(3);
  }

  if (tree->GetEntries() != 2) {
    Error("validate_written_object_tree", "expected 2 entries, got %lld", tree->GetEntries());
    gSystem->Exit(4);
  }

  Int_t event = 0;
  WrittenTreeObject* final_state = nullptr;
  tree->SetBranchAddress("event", &event);
  tree->SetBranchAddress("FinalState", &final_state);

  const Int_t expected_event[2] = {1, 2};
  const Double_t expected_pt[2] = {10.5, 20.5};
  const Double_t expected_eta[2] = {-0.25, 0.75};
  const Double_t expected_coords[2][2] = {{1.0, 2.0}, {3.0, 4.0}};
  const char* expected_label[2] = {"first", "second"};

  for (Long64_t entry = 0; entry < 2; ++entry) {
    tree->GetEntry(entry);
    if (event != expected_event[entry]) {
      Error("validate_written_object_tree", "entry %lld event mismatch", entry);
      gSystem->Exit(5);
    }
    if (!final_state) {
      Error("validate_written_object_tree", "entry %lld missing object", entry);
      gSystem->Exit(6);
    }
    if (final_state->pt != expected_pt[entry] || final_state->eta != expected_eta[entry]) {
      Error("validate_written_object_tree", "entry %lld scalar object mismatch", entry);
      gSystem->Exit(7);
    }
    if (final_state->coords[0] != expected_coords[entry][0] ||
        final_state->coords[1] != expected_coords[entry][1]) {
      Error("validate_written_object_tree", "entry %lld coords mismatch", entry);
      gSystem->Exit(8);
    }
    if (final_state->label != expected_label[entry]) {
      Error("validate_written_object_tree", "entry %lld label mismatch", entry);
      gSystem->Exit(9);
    }
  }

  gSystem->Exit(0);
}
