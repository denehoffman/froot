#include "TError.h"
#include "TFile.h"
#include "TKey.h"
#include "TString.h"
#include "TSystem.h"

#include <vector>

class WrittenVectorObject {
 public:
  Int_t count = 0;
  std::vector<int> values;
  TString label;

  ClassDefNV(WrittenVectorObject, 1);
};

class WrittenStringVectorObject {
 public:
  Int_t count = 0;
  std::vector<TString> labels;
  TString title;

  ClassDefNV(WrittenStringVectorObject, 1);
};

class WrittenVectorPoint {
 public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(WrittenVectorPoint, 1);
};

class WrittenObjectVectorObject {
 public:
  Int_t count = 0;
  std::vector<WrittenVectorPoint> items;
  TString label;

  ClassDefNV(WrittenObjectVectorObject, 1);
};

ClassImp(WrittenVectorObject);
ClassImp(WrittenStringVectorObject);
ClassImp(WrittenVectorPoint);
ClassImp(WrittenObjectVectorObject);

namespace {
void require(bool condition, const char* message, int code) {
  if (!condition) {
    Error("validate_written_stl_objects", "%s", message);
    gSystem->Exit(code);
  }
}
}

void validate_written_stl_objects(
    const char* primitive_path,
    const char* tstring_path,
    const char* object_path) {
  {
    TFile file(primitive_path, "READ");
    require(!file.IsZombie(), "primitive vector file is zombie", 2);
    auto* key = file.GetKey("vector_object");
    require(key != nullptr, "missing primitive vector object", 3);
    auto* object =
        static_cast<WrittenVectorObject*>(key->ReadObjectAny(WrittenVectorObject::Class()));
    require(object != nullptr, "primitive vector object unreadable", 4);
    require(object->count == 7, "primitive vector count mismatch", 5);
    require(object->label == "seven", "primitive vector label mismatch", 6);
    require(object->values.size() == 3, "primitive vector length mismatch", 7);
    require(
        object->values[0] == 10 && object->values[1] == 20 && object->values[2] == 30,
        "primitive vector contents mismatch",
        8);
  }

  {
    TFile file(tstring_path, "READ");
    require(!file.IsZombie(), "TString vector file is zombie", 12);
    auto* key = file.GetKey("string_vector_object");
    require(key != nullptr, "missing TString vector object", 13);
    auto* object = static_cast<WrittenStringVectorObject*>(
        key->ReadObjectAny(WrittenStringVectorObject::Class()));
    require(object != nullptr, "TString vector object unreadable", 14);
    require(object->count == 7, "TString vector count mismatch", 15);
    require(object->title == "demo", "TString vector title mismatch", 16);
    require(object->labels.size() == 3, "TString vector length mismatch", 17);
    require(
        object->labels[0] == "one" && object->labels[1] == "two" &&
            object->labels[2] == "three",
        "TString vector contents mismatch",
        18);
  }

  {
    TFile file(object_path, "READ");
    require(!file.IsZombie(), "object vector file is zombie", 22);
    auto* key = file.GetKey("object_vector_object");
    require(key != nullptr, "missing object vector object", 23);
    auto* object = static_cast<WrittenObjectVectorObject*>(
        key->ReadObjectAny(WrittenObjectVectorObject::Class()));
    require(object != nullptr, "object vector object unreadable", 24);
    require(object->count == 2, "object vector count mismatch", 25);
    require(object->label == "demo", "object vector label mismatch", 26);
    require(object->items.size() == 2, "object vector length mismatch", 27);
    require(
        object->items[0].x == 1.0 && object->items[0].y == 2.0 &&
            object->items[1].x == 3.0 && object->items[1].y == 5.0,
        "object vector contents mismatch",
        28);
  }

  gSystem->Exit(0);
}
