#include "TFile.h"
#include "TString.h"
#include <vector>

#ifdef __CLING__
#pragma link C++ class DemoNestedVectorObject+;
#endif

class DemoNestedVectorObject {
 public:
  Int_t id = 0;
  std::vector<std::vector<int>> items;
  TString label;

  ClassDefNV(DemoNestedVectorObject, 1);
};

void generate_stl_nested_vector_object() {
  TFile file("tests/fixtures/data/stl_nested_vector_object.root", "RECREATE");

  DemoNestedVectorObject value;
  value.id = 21;
  value.items = {
      {1, 2},
      {3, 4, 5},
  };
  value.label = "nested vector demo";

  file.WriteObject(&value, "value");
  file.Close();
}
