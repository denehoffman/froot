#include "TFile.h"
#include "TString.h"
#include "TTree.h"

class DemoSplitBase {
 public:
  Int_t id = 0;
  TString label;

  ClassDefNV(DemoSplitBase, 1);
};

class DemoSplitBasePoint {
 public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoSplitBasePoint, 1);
};

class DemoSplitDerived : public DemoSplitBase {
 public:
  DemoSplitBasePoint point;
  Bool_t flag = kFALSE;

  ClassDefNV(DemoSplitDerived, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoSplitBase+;
#pragma link C++ class DemoSplitBasePoint+;
#pragma link C++ class DemoSplitDerived+;
#endif

void generate_split_base_object() {
  TFile file("tests/fixtures/data/split_base_object.root", "RECREATE");

  DemoSplitDerived value;
  TTree tree("Events", "split object layout with base-class fields");
  tree.Branch("value", "DemoSplitDerived", &value, 32000, 99);

  value.id = 10;
  value.label = "alpha";
  value.point.x = 1.25;
  value.point.y = 2.5;
  value.flag = kTRUE;
  tree.Fill();

  value.id = 11;
  value.label = "";
  value.point.x = 2.25;
  value.point.y = 4.5;
  value.flag = kFALSE;
  tree.Fill();

  value.id = 12;
  value.label = "omega value";
  value.point.x = 3.25;
  value.point.y = 6.5;
  value.flag = kTRUE;
  tree.Fill();

  tree.Write();
  file.Close();
}
