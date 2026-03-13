#include "TFile.h"
#include "TList.h"
#include "TSystem.h"

void validate_created_empty(const char* path) {
  TFile file(path, "READ");
  if (file.IsZombie()) {
    Error("validate_created_empty", "ROOT marked file as zombie");
    gSystem->Exit(2);
  }

  auto* keys = file.GetListOfKeys();
  if (!keys) {
    Error("validate_created_empty", "GetListOfKeys returned null");
    gSystem->Exit(3);
  }

  if (file.GetNkeys() != 0 || keys->GetSize() != 0) {
    Error(
        "validate_created_empty",
        "expected empty file, got %d keys and list size %d",
        file.GetNkeys(),
        keys->GetSize());
    gSystem->Exit(4);
  }

  gSystem->Exit(0);
}
