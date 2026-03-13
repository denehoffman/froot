#include "TClonesArray.h"
#include "TFile.h"
#include "TObject.h"
#include "TString.h"

#ifdef __CLING__
#pragma link C++ class DemoClone+;
#endif

class DemoClone : public TObject {
 public:
  Int_t count = 0;
  Float_t weight = 0.0f;
  TString label;

  DemoClone() = default;
  DemoClone(Int_t count_, Float_t weight_, const char *label_)
      : count(count_), weight(weight_), label(label_) {}

  ClassDef(DemoClone, 1);
};

void generate_top_level_clones() {
  TFile file("tests/fixtures/data/top_level_clones.root", "RECREATE");

  auto *clones = new TClonesArray("DemoClone", 2);
  clones->SetName("Clones");

  new ((*clones)[0]) DemoClone(1, 1.5f, "one");
  new ((*clones)[1]) DemoClone(2, 2.5f, "two");

  file.WriteObject(clones, "clones");
  file.Close();
}
