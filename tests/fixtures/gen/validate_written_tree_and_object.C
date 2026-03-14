#include "TFile.h"
#include "TTree.h"
#include "TString.h"
#include "TError.h"
#include "TKey.h"
#include "TSystem.h"

class AnotherWrittenObject {
 public:
  ULong64_t value = 0;
  Bool_t enabled = false;

  ClassDefNV(AnotherWrittenObject, 1);
};

ClassImp(AnotherWrittenObject);

void validate_written_tree_and_object(const char* path) {
  TFile file(path, "READ");
  if (file.IsZombie()) {
    Error("validate_written_tree_and_object", "ROOT marked file as zombie");
    gSystem->Exit(2);
  }

  if (file.GetNkeys() != 2) {
    Error(
        "validate_written_tree_and_object",
        "expected 2 keys, got %d",
        file.GetNkeys());
    gSystem->Exit(3);
  }

  auto* tree = dynamic_cast<TTree*>(file.Get("Events"));
  if (!tree) {
    Error("validate_written_tree_and_object", "missing Events tree");
    gSystem->Exit(4);
  }

  if (tree->GetEntries() != 2) {
    Error(
        "validate_written_tree_and_object",
        "expected 2 entries, got %lld",
        tree->GetEntries());
    gSystem->Exit(5);
  }

  Int_t run = 0;
  Double_t px = 0.0;
  tree->SetBranchAddress("run", &run);
  tree->SetBranchAddress("px", &px);
  tree->GetEntry(0);
  if (run != 1 || px != 1.5) {
    Error("validate_written_tree_and_object", "first tree entry mismatch");
    gSystem->Exit(6);
  }
  tree->GetEntry(1);
  if (run != 2 || px != 2.5) {
    Error("validate_written_tree_and_object", "second tree entry mismatch");
    gSystem->Exit(7);
  }

  auto* key = file.GetKey("summary");
  if (!key) {
    Error("validate_written_tree_and_object", "missing summary key");
    gSystem->Exit(8);
  }

  auto* object = static_cast<AnotherWrittenObject*>(
      key->ReadObjectAny(AnotherWrittenObject::Class()));
  if (!object) {
    Error("validate_written_tree_and_object", "missing or unreadable summary object");
    gSystem->Exit(9);
  }

  if (object->value != 42 || !object->enabled) {
    Error("validate_written_tree_and_object", "summary object mismatch");
    gSystem->Exit(10);
  }

  gSystem->Exit(0);
}
