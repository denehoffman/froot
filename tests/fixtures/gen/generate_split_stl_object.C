#include "TFile.h"
#include "TString.h"
#include "TTree.h"

#include <vector>

class DemoSplitStlInner {
public:
  Int_t id = 0;
  std::vector<Int_t> values;
  std::vector<TString> labels;

  ClassDefNV(DemoSplitStlInner, 1);
};

class DemoSplitStlValue {
public:
  Int_t event = 0;
  DemoSplitStlInner inner;

  ClassDefNV(DemoSplitStlValue, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoSplitStlInner+;
#pragma link C++ class DemoSplitStlValue+;
#endif

void generate_split_stl_object() {
  TFile file("tests/fixtures/data/split_stl_object.root", "RECREATE");

  DemoSplitStlValue value;
  TTree tree("Events", "split STL object layout");
  tree.Branch("value", "DemoSplitStlValue", &value, 32000, 99);

  value.event = 1;
  value.inner.id = 10;
  value.inner.values = {1, 2};
  value.inner.labels = {"alpha", "beta"};
  tree.Fill();

  value.event = 2;
  value.inner.id = 11;
  value.inner.values = {};
  value.inner.labels = {"solo"};
  tree.Fill();

  value.event = 3;
  value.inner.id = 12;
  value.inner.values = {-1, -2, -3};
  value.inner.labels = {};
  tree.Fill();

  tree.Write();
  file.Close();
}
