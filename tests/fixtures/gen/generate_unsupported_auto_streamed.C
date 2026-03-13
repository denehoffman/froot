#include "TFile.h"

class DemoAuto {
 public:
  Int_t count = 0;
  Float_t weight = 0.0f;
};

void generate_unsupported_auto_streamed() {
  TFile file("tests/fixtures/data/unsupported_auto_streamed.root", "RECREATE");

  DemoAuto value;
  value.count = 7;
  value.weight = 3.5f;

  file.WriteObject(&value, "value");
  file.Close();
}
