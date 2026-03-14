#include "TFile.h"
#include "TString.h"
#include "TError.h"
#include "TKey.h"
#include "TSystem.h"

class WrittenObject {
 public:
  Int_t count = 0;
  TString label;

  ClassDefNV(WrittenObject, 1);
};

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

  gSystem->Exit(0);
}
