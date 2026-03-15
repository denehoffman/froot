#include "TFile.h"
#include "TTree.h"

class DemoSplitJaggedInner {
public:
  Int_t m = 0;
  Float_t* weights = nullptr; //[m]

  ClassDefNV(DemoSplitJaggedInner, 1);
};

class DemoSplitJagged {
public:
  Int_t n = 0;
  Double_t* samples = nullptr; //[n]
  DemoSplitJaggedInner inner;

  ClassDefNV(DemoSplitJagged, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoSplitJaggedInner+;
#pragma link C++ class DemoSplitJagged+;
#endif

void generate_split_jagged_object() {
  TFile file("tests/fixtures/data/split_jagged_object.root", "RECREATE");

  DemoSplitJagged value;
  TTree tree("Events", "split jagged object layout");
  tree.Branch("value", "DemoSplitJagged", &value, 32000, 99);

  value.n = 0;
  value.inner.m = 1;
  value.samples = nullptr;
  value.inner.weights = new Float_t[1]{10.5f};
  tree.Fill();
  delete[] value.inner.weights;
  value.inner.weights = nullptr;

  value.n = 2;
  value.samples = new Double_t[2]{1.25, 2.5};
  value.inner.m = 3;
  value.inner.weights = new Float_t[3]{20.5f, 21.5f, 22.5f};
  tree.Fill();
  delete[] value.samples;
  delete[] value.inner.weights;
  value.samples = nullptr;
  value.inner.weights = nullptr;

  value.n = 3;
  value.samples = new Double_t[3]{-1.0, -2.0, -3.0};
  value.inner.m = 2;
  value.inner.weights = new Float_t[2]{30.5f, 31.5f};
  tree.Fill();
  delete[] value.samples;
  delete[] value.inner.weights;
  value.samples = nullptr;
  value.inner.weights = nullptr;

  tree.Write();
  file.Close();
}
