#include "TDirectory.h"
#include "TError.h"
#include "TFile.h"
#include "TSystem.h"
#include "TTree.h"

class AnotherWrittenObject {
public:
  ULong64_t value;
  Bool_t enabled;
};

void validate_written_directory(const char *path) {
  TFile file(path, "READ");
  if (file.IsZombie()) {
    Error("validate_written_directory", "failed to open %s", path);
    gSystem->Exit(1);
  }

  TDirectory *dir = file.GetDirectory("analysis");
  if (dir == nullptr) {
    Error("validate_written_directory", "missing directory");
    gSystem->Exit(2);
  }

  TTree *tree = nullptr;
  dir->GetObject("Events", tree);
  if (tree == nullptr) {
    Error("validate_written_directory", "missing tree");
    gSystem->Exit(3);
  }
  if (tree->GetEntries() != 2) {
    Error("validate_written_directory", "unexpected entry count: %lld", tree->GetEntries());
    gSystem->Exit(4);
  }

  AnotherWrittenObject *object = nullptr;
  dir->GetObject("summary", object);
  if (object == nullptr) {
    Error("validate_written_directory", "missing object");
    gSystem->Exit(5);
  }
  if (object->value != 42 || object->enabled != kTRUE) {
    Error("validate_written_directory", "unexpected object contents");
    gSystem->Exit(6);
  }

  TDirectory *sub = dir->GetDirectory("sub");
  if (sub == nullptr) {
    Error("validate_written_directory", "missing nested sub directory");
    gSystem->Exit(7);
  }

  TTree *nestedTree = nullptr;
  sub->GetObject("MoreEvents", nestedTree);
  if (nestedTree == nullptr || nestedTree->GetEntries() != 2) {
    Error("validate_written_directory", "unexpected nested tree");
    gSystem->Exit(8);
  }

  TDirectory *meta = dir->GetDirectory("meta");
  if (meta == nullptr) {
    Error("validate_written_directory", "missing nested meta directory");
    gSystem->Exit(9);
  }

  AnotherWrittenObject *nestedObject = nullptr;
  meta->GetObject("summary", nestedObject);
  if (nestedObject == nullptr) {
    Error("validate_written_directory", "missing nested object");
    gSystem->Exit(10);
  }
  if (nestedObject->value != 99 || nestedObject->enabled != kFALSE) {
    Error("validate_written_directory", "unexpected nested object contents");
    gSystem->Exit(11);
  }
}
