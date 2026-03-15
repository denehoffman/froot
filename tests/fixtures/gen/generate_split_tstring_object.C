#include "TFile.h"
#include "TString.h"
#include "TTree.h"

class DemoSplitLabelInner {
public:
  TString note;

  ClassDefNV(DemoSplitLabelInner, 1);
};

class DemoSplitLabel {
public:
  Int_t id = 0;
  TString label;
  DemoSplitLabelInner inner;

  ClassDefNV(DemoSplitLabel, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoSplitLabelInner+;
#pragma link C++ class DemoSplitLabel+;
#endif

void generate_split_tstring_object() {
  TFile file("tests/fixtures/data/split_tstring_object.root", "RECREATE");

  DemoSplitLabel value;
  TTree tree("Events", "split TString object layout");
  tree.Branch("value", "DemoSplitLabel", &value, 32000, 99);

  value.id = 1;
  value.label = "alpha";
  value.inner.note = "first";
  tree.Fill();

  value.id = 2;
  value.label = "";
  value.inner.note = "second note";
  tree.Fill();

  value.id = 3;
  value.label = "omega value";
  value.inner.note = "third";
  tree.Fill();

  tree.Write();
  file.Close();
}
