#include "TFile.h"
#include "TString.h"
#include "TError.h"
#include "TKey.h"
#include "TSystem.h"

class WrittenNestedObject {
 public:
  Double_t ratio = 0.0;
  TString name;

  ClassDefNV(WrittenNestedObject, 1);
};

class WrittenObject {
 public:
  Int_t count = 0;
  TString label;
  Double_t coords[3] = {0.0, 0.0, 0.0};
  WrittenNestedObject nested;

  ClassDefNV(WrittenObject, 1);
};

class AnotherWrittenObject {
 public:
  ULong64_t value = 0;
  Bool_t enabled = false;

  ClassDefNV(AnotherWrittenObject, 1);
};

ClassImp(WrittenNestedObject);
ClassImp(WrittenObject);
ClassImp(AnotherWrittenObject);

void validate_written_objects(const char* path) {
  TFile file(path, "READ");
  if (file.IsZombie()) {
    Error("validate_written_objects", "ROOT marked file as zombie");
    gSystem->Exit(2);
  }

  if (file.GetNkeys() != 2) {
    Error(
        "validate_written_objects",
        "expected 2 keys, got %d",
        file.GetNkeys());
    gSystem->Exit(3);
  }

  auto* event_key = file.GetKey("event");
  if (!event_key) {
    Error("validate_written_objects", "missing event key");
    gSystem->Exit(4);
  }

  auto* event =
      static_cast<WrittenObject*>(event_key->ReadObjectAny(WrittenObject::Class()));
  if (!event) {
    Error("validate_written_objects", "missing or unreadable event object");
    gSystem->Exit(5);
  }

  if (event->count != 7 || event->label != "seven" ||
      event->coords[0] != 1.5 || event->coords[1] != 2.5 ||
      event->coords[2] != 3.5 || event->nested.ratio != 0.25 ||
      event->nested.name != "quarter") {
    Error("validate_written_objects", "event object mismatch");
    gSystem->Exit(6);
  }

  auto* summary_key = file.GetKey("summary");
  if (!summary_key) {
    Error("validate_written_objects", "missing summary key");
    gSystem->Exit(7);
  }

  auto* summary = static_cast<AnotherWrittenObject*>(
      summary_key->ReadObjectAny(AnotherWrittenObject::Class()));
  if (!summary) {
    Error("validate_written_objects", "missing or unreadable summary object");
    gSystem->Exit(8);
  }

  if (summary->value != 42 || !summary->enabled) {
    Error("validate_written_objects", "summary object mismatch");
    gSystem->Exit(9);
  }

  gSystem->Exit(0);
}
