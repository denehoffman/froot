#include "TError.h"
#include "TFile.h"
#include "TString.h"
#include "TSystem.h"
#include "TTree.h"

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
    Error("validate_written_stl_object_tree", "%s", message);
    gSystem->Exit(code);
  }
}
}

void validate_written_stl_object_tree(
    const char* primitive_path,
    const char* tstring_path,
    const char* object_path) {
  {
    TFile file(primitive_path, "READ");
    require(!file.IsZombie(), "primitive vector tree file is zombie", 2);
    auto* tree = dynamic_cast<TTree*>(file.Get("Events"));
    require(tree != nullptr, "missing primitive vector tree", 3);
    Int_t event = 0;
    WrittenVectorObject* final_state = nullptr;
    tree->SetBranchAddress("event", &event);
    tree->SetBranchAddress("FinalState", &final_state);
    tree->GetEntry(0);
    require(event == 1, "primitive vector tree event mismatch", 4);
    require(final_state != nullptr, "primitive vector tree object missing", 5);
    require(final_state->values.size() == 2, "primitive vector tree length mismatch", 6);
    require(final_state->values[0] == 1 && final_state->values[1] == 2, "primitive vector tree contents mismatch", 7);
    tree->GetEntry(1);
    require(event == 2, "primitive vector tree second event mismatch", 8);
    require(final_state->values.size() == 3, "primitive vector tree second length mismatch", 9);
    require(final_state->values[0] == 3 && final_state->values[1] == 4 && final_state->values[2] == 5, "primitive vector tree second contents mismatch", 10);
  }

  {
    TFile file(tstring_path, "READ");
    require(!file.IsZombie(), "TString vector tree file is zombie", 12);
    auto* tree = dynamic_cast<TTree*>(file.Get("Events"));
    require(tree != nullptr, "missing TString vector tree", 13);
    Int_t event = 0;
    WrittenStringVectorObject* final_state = nullptr;
    tree->SetBranchAddress("event", &event);
    tree->SetBranchAddress("FinalState", &final_state);
    tree->GetEntry(0);
    require(event == 1, "TString vector tree event mismatch", 14);
    require(final_state != nullptr, "TString vector tree object missing", 15);
    require(final_state->labels.size() == 2, "TString vector tree length mismatch", 16);
    require(final_state->labels[0] == "alpha" && final_state->labels[1] == "beta", "TString vector tree contents mismatch", 17);
    tree->GetEntry(1);
    require(event == 2, "TString vector tree second event mismatch", 18);
    require(final_state->labels.size() == 3, "TString vector tree second length mismatch", 19);
    require(final_state->labels[0] == "gamma" && final_state->labels[1] == "delta" && final_state->labels[2] == "epsilon", "TString vector tree second contents mismatch", 20);
  }

  {
    TFile file(object_path, "READ");
    require(!file.IsZombie(), "object vector tree file is zombie", 22);
    auto* tree = dynamic_cast<TTree*>(file.Get("Events"));
    require(tree != nullptr, "missing object vector tree", 23);
    Int_t event = 0;
    WrittenObjectVectorObject* final_state = nullptr;
    tree->SetBranchAddress("event", &event);
    tree->SetBranchAddress("FinalState", &final_state);
    tree->GetEntry(0);
    require(event == 1, "object vector tree event mismatch", 24);
    require(final_state != nullptr, "object vector tree object missing", 25);
    require(final_state->items.size() == 2, "object vector tree length mismatch", 26);
    require(final_state->items[0].x == 1.0 && final_state->items[0].y == 2.0 &&
            final_state->items[1].x == 3.0 && final_state->items[1].y == 5.0,
            "object vector tree contents mismatch", 27);
    tree->GetEntry(1);
    require(event == 2, "object vector tree second event mismatch", 28);
    require(final_state->items.size() == 1, "object vector tree second length mismatch", 29);
    require(final_state->items[0].x == 8.0 && final_state->items[0].y == 13.0,
            "object vector tree second contents mismatch", 30);
  }

  gSystem->Exit(0);
}
