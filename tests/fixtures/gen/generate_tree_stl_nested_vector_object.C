#include "TFile.h"
#include "TString.h"
#include "TTree.h"
#include <vector>

#ifdef __CLING__
#pragma link C++ class DemoTreeNestedVectorObject+;
#endif

class DemoTreeNestedVectorObject {
 public:
  Int_t id = 0;
  std::vector<std::vector<int>> items;
  TString label;

  ClassDefNV(DemoTreeNestedVectorObject, 1);
};

void generate_tree_stl_nested_vector_object() {
  TFile file("tests/fixtures/data/tree_stl_nested_vector_object.root", "RECREATE");
  TTree tree("Events", "tree object branches with std::vector<std::vector<int>>");

  auto *value = new DemoTreeNestedVectorObject();
  tree.Branch("value", &value, 32000, 0);

  value->id = 101;
  value->items = {
      {1, 2},
      {3, 4},
  };
  value->label = "first";
  tree.Fill();

  value->id = 202;
  value->items = {
      {5, 6, 7},
  };
  value->label = "second";
  tree.Fill();

  tree.Write();
  delete value;
  file.Close();
}
