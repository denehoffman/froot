#include "TFile.h"
#include "TString.h"
#include <vector>

#ifdef __CLING__
#pragma link C++ class DemoVectorPoint+;
#pragma link C++ class DemoObjectVectorObject+;
#endif

class DemoVectorPoint {
 public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoVectorPoint, 1);
};

class DemoObjectVectorObject {
 public:
  Int_t id = 0;
  DemoVectorPoint point;
  std::vector<DemoVectorPoint> items;
  TString label;

  ClassDefNV(DemoObjectVectorObject, 1);
};

void generate_stl_object_vector_object() {
  TFile file("tests/fixtures/data/stl_object_vector_object.root", "RECREATE");

  DemoObjectVectorObject value;
  value.id = 13;
  value.point = DemoVectorPoint{8.0, 13.0};
  value.items = {
      DemoVectorPoint{1.0, 2.0},
      DemoVectorPoint{3.0, 5.0},
  };
  value.label = "object vector demo";

  file.WriteObject(&value, "value");
  file.Close();
}
