#include "TFile.h"
#include "TString.h"
#include <map>

#ifdef __CLING__
#pragma link C++ class DemoMapPoint+;
#pragma link C++ class DemoObjectMapObject+;
#endif

class DemoMapPoint {
 public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoMapPoint, 1);
};

class DemoObjectMapObject {
 public:
  Int_t id = 0;
  std::map<TString, DemoMapPoint> values;
  TString label;

  ClassDefNV(DemoObjectMapObject, 1);
};

void generate_stl_object_map_object() {
  TFile file("tests/fixtures/data/stl_object_map_object.root", "RECREATE");

  DemoObjectMapObject value;
  value.id = 17;
  value.values["first"] = DemoMapPoint{1.0, 2.0};
  value.values["second"] = DemoMapPoint{3.0, 5.0};
  value.label = "object map demo";

  file.WriteObject(&value, "value");
  file.Close();
}
