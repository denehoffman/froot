#include "TFile.h"
#include "TTree.h"

#include <vector>

class DemoSplitVectorPoint {
public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoSplitVectorPoint, 1);
};

class DemoSplitVectorInner {
public:
  std::vector<DemoSplitVectorPoint> points;

  ClassDefNV(DemoSplitVectorInner, 1);
};

class DemoSplitVectorValue {
public:
  Int_t id = 0;
  DemoSplitVectorInner inner;

  ClassDefNV(DemoSplitVectorValue, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoSplitVectorPoint+;
#pragma link C++ class std::vector<DemoSplitVectorPoint>+;
#pragma link C++ class DemoSplitVectorInner+;
#pragma link C++ class DemoSplitVectorValue+;
#endif

void generate_split_object_vector_object() {
  TFile file("tests/fixtures/data/split_object_vector_object.root", "RECREATE");

  DemoSplitVectorValue value;
  TTree tree("Events", "split vector<object> layout");
  tree.Branch("value", "DemoSplitVectorValue", &value, 32000, 99);

  value.id = 1;
  value.inner.points = {{1.0, 2.0}, {3.0, 4.0}};
  tree.Fill();

  value.id = 2;
  value.inner.points = {};
  tree.Fill();

  value.id = 3;
  value.inner.points = {{-1.5, -2.5}};
  tree.Fill();

  tree.Write();
  file.Close();
}
