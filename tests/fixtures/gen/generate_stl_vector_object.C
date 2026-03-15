#include "TFile.h"
#include "TString.h"
#include <vector>

#ifdef __CLING__
#pragma link C++ class DemoVectorObject+;
#endif

class DemoVectorObject {
 public:
  Int_t id = 0;
  std::vector<int> items;
  TString label;

  ClassDefNV(DemoVectorObject, 1);
};

void generate_stl_vector_object() {
  TFile file("tests/fixtures/data/stl_vector_object.root", "RECREATE");

  DemoVectorObject value;
  value.id = 7;
  value.items = {1, 2, 3, 5};
  value.label = "vector demo";

  file.WriteObject(&value, "value");
  file.Close();
}
