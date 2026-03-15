#include "TFile.h"
#include "TString.h"
#include <vector>

#ifdef __CLING__
#pragma link C++ class DemoStringVectorObject+;
#endif

class DemoStringVectorObject {
 public:
  Int_t id = 0;
  std::vector<TString> items;
  TString label;

  ClassDefNV(DemoStringVectorObject, 1);
};

void generate_stl_tstring_object() {
  TFile file("tests/fixtures/data/stl_tstring_object.root", "RECREATE");

  DemoStringVectorObject value;
  value.id = 9;
  value.items = {"alpha", "beta", "gamma"};
  value.label = "string vector demo";

  file.WriteObject(&value, "value");
  file.Close();
}
