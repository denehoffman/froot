#include "TFile.h"
#include "TTree.h"

class DemoPoint {
public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoPoint, 1);
};

class DemoNestedSplit {
public:
  Int_t id = 0;
  DemoPoint point;

  ClassDefNV(DemoNestedSplit, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoPoint+;
#pragma link C++ class DemoNestedSplit+;
#endif

void generate_nested_split_object() {
  TFile file("tests/fixtures/data/nested_split_object.root", "RECREATE");

  DemoNestedSplit value;
  TTree tree("Events", "nested split object layout");
  tree.Branch("value", "DemoNestedSplit", &value, 32000, 99);

  for (Int_t entry = 0; entry < 3; ++entry) {
    value.id = entry + 10;
    value.point.x = 1.25 + static_cast<Double_t>(entry);
    value.point.y = 2.5 + static_cast<Double_t>(entry * 2);
    tree.Fill();
  }

  tree.Write();
  file.Close();
}
