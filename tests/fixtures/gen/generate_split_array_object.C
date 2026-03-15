#include "TFile.h"
#include "TTree.h"

class DemoSplitArrayInner {
public:
  Float_t axes[3] = {0.0f, 0.0f, 0.0f};

  ClassDefNV(DemoSplitArrayInner, 1);
};

class DemoSplitArray {
public:
  Int_t id = 0;
  Double_t coords[2] = {0.0, 0.0};
  DemoSplitArrayInner inner;

  ClassDefNV(DemoSplitArray, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoSplitArrayInner+;
#pragma link C++ class DemoSplitArray+;
#endif

void generate_split_array_object() {
  TFile file("tests/fixtures/data/split_array_object.root", "RECREATE");

  DemoSplitArray value;
  TTree tree("Events", "split fixed-array object layout");
  tree.Branch("value", "DemoSplitArray", &value, 32000, 99);

  value.id = 1;
  value.coords[0] = 1.0;
  value.coords[1] = 1.5;
  value.inner.axes[0] = 10.0f;
  value.inner.axes[1] = 11.0f;
  value.inner.axes[2] = 12.0f;
  tree.Fill();

  value.id = 2;
  value.coords[0] = -2.0;
  value.coords[1] = -2.5;
  value.inner.axes[0] = 20.0f;
  value.inner.axes[1] = 21.0f;
  value.inner.axes[2] = 22.0f;
  tree.Fill();

  value.id = 3;
  value.coords[0] = 3.0;
  value.coords[1] = 3.5;
  value.inner.axes[0] = 30.0f;
  value.inner.axes[1] = 31.0f;
  value.inner.axes[2] = 32.0f;
  tree.Fill();

  tree.Write();
  file.Close();
}
