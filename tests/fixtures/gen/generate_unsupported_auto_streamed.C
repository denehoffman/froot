#include "TFile.h"
#include "Rtypes.h"
#include "TString.h"
#include <map>
#include <vector>

#ifdef __CLING__
#pragma link C++ class DemoAuto+;
#pragma link C++ class DemoNested+;
#pragma link C++ class DemoPoint+;
#pragma link C++ class DemoBase+;
#pragma link C++ class DemoComposite+;
#endif

class DemoAuto {
 public:
  Int_t count = 0;
  Float_t weight = 0.0f;
  Double_t coords[2] = {0.0, 0.0};
  TString label;

  ClassDefNV(DemoAuto, 1);
};

class DemoPoint {
 public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoPoint, 1);
};

class DemoNested {
 public:
  std::vector<std::map<int, int>> items;

  ClassDefNV(DemoNested, 1);
};

class DemoBase {
 public:
  Int_t id = 0;
  TString note;

  ClassDefNV(DemoBase, 1);
};

class DemoComposite : public DemoBase {
 public:
  DemoPoint point;
  Bool_t flag = false;

  ClassDefNV(DemoComposite, 1);
};

void generate_unsupported_auto_streamed() {
  TFile file("tests/fixtures/data/unsupported_auto_streamed.root", "RECREATE");

  DemoAuto value;
  value.count = 7;
  value.weight = 3.5f;
  value.coords[0] = 1.25;
  value.coords[1] = 2.5;
  value.label = "demo";

  DemoNested nested;
  nested.items = {
      {{1, 2}, {3, 4}},
      {{5, 6}},
  };

  DemoComposite composite;
  composite.id = 42;
  composite.note = "base";
  composite.point.x = -1.5;
  composite.point.y = 9.25;
  composite.flag = true;

  file.WriteObject(&value, "value");
  file.WriteObject(&nested, "nested");
  file.WriteObject(&composite, "composite");
  file.Close();
}
