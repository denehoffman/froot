#include "TFile.h"
#include "TString.h"
#include <vector>

class DemoAuto {
 public:
  Int_t count = 0;
  Float_t weight = 0.0f;
  Double_t coords[2] = {0.0, 0.0};
  TString label;
};

class DemoNested {
 public:
  std::vector<int> items;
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
  nested.items = {1, 2, 3};

  file.WriteObject(&value, "value");
  file.WriteObject(&nested, "nested");
  file.Close();
}
