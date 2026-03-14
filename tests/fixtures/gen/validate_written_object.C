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

ClassImp(WrittenNestedObject);
ClassImp(WrittenObject);

void validate_written_object(const char* path) {
  TFile file(path, "READ");
  if (file.IsZombie()) {
    Error("validate_written_object", "ROOT marked file as zombie");
    gSystem->Exit(2);
  }

  auto* key = file.GetKey("event");
  if (!key) {
    Error("validate_written_object", "missing event key");
    gSystem->Exit(3);
  }

  auto* object =
      static_cast<WrittenObject*>(key->ReadObjectAny(WrittenObject::Class()));
  if (!object) {
    Error("validate_written_object", "missing or unreadable event object");
    gSystem->Exit(4);
  }

  if (object->count != 7) {
    Error(
        "validate_written_object",
        "expected count 7, got %d",
        object->count);
    gSystem->Exit(5);
  }

  if (object->label != "seven") {
    Error(
        "validate_written_object",
        "expected label seven, got %s",
        object->label.Data());
    gSystem->Exit(6);
  }

  if (object->coords[0] != 1.5 || object->coords[1] != 2.5 ||
      object->coords[2] != 3.5) {
    Error("validate_written_object", "coords mismatch");
    gSystem->Exit(7);
  }

  if (object->nested.ratio != 0.25) {
    Error(
        "validate_written_object",
        "expected nested ratio 0.25, got %f",
        object->nested.ratio);
    gSystem->Exit(8);
  }

  if (object->nested.name != "quarter") {
    Error(
        "validate_written_object",
        "expected nested name quarter, got %s",
        object->nested.name.Data());
    gSystem->Exit(9);
  }

  gSystem->Exit(0);
}
