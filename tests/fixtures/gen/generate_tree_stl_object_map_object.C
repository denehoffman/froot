#include "TFile.h"
#include "TString.h"
#include "TTree.h"
#include <map>

#ifdef __CLING__
#pragma link C++ class DemoTreeMapPoint+;
#pragma link C++ class DemoTreeObjectMapObject+;
#endif

class DemoTreeMapPoint {
 public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoTreeMapPoint, 1);
};

class DemoTreeObjectMapObject {
 public:
  Int_t id = 0;
  std::map<TString, DemoTreeMapPoint> values;
  TString label;

  ClassDefNV(DemoTreeObjectMapObject, 1);
};

void generate_tree_stl_object_map_object() {
  TFile file("tests/fixtures/data/tree_stl_object_map_object.root", "RECREATE");
  TTree tree("Events", "tree object branches with std::map<TString, object>");

  auto *value = new DemoTreeObjectMapObject();
  tree.Branch("value", &value, 32000, 0);

  value->id = 101;
  value->values.clear();
  value->values["alpha"] = DemoTreeMapPoint{1.0, 2.0};
  value->values["beta"] = DemoTreeMapPoint{3.0, 4.0};
  value->label = "first";
  tree.Fill();

  value->id = 202;
  value->values.clear();
  value->values["gamma"] = DemoTreeMapPoint{5.0, 6.0};
  value->label = "second";
  tree.Fill();

  tree.Write();
  delete value;
  file.Close();
}
