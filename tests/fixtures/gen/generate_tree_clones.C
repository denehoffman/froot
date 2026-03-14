#include "TClonesArray.h"
#include "TFile.h"
#include "TObject.h"
#include "TString.h"
#include "TTree.h"

#ifdef __CLING__
#pragma link C++ class DemoTreeClone+;
#endif

class DemoTreeClone : public TObject {
 public:
  Int_t count = 0;
  Float_t weight = 0.0f;
  TString label;

  DemoTreeClone() = default;
  DemoTreeClone(Int_t count_, Float_t weight_, const char *label_)
      : count(count_), weight(weight_), label(label_) {}

  ClassDef(DemoTreeClone, 1);
};

void generate_tree_clones() {
  TFile file("tests/fixtures/data/tree_clones.root", "RECREATE");

  Int_t event = 0;
  auto *clones = new TClonesArray("DemoTreeClone", 4);
  clones->SetName("clones");

  TTree tree("Events", "tree clones");
  tree.Branch("event", &event, "event/I");
  tree.Branch("clones", &clones, 32000, 0);

  event = 1;
  clones->Clear();
  new ((*clones)[0]) DemoTreeClone(1, 1.5f, "one");
  new ((*clones)[1]) DemoTreeClone(2, 2.5f, "two");
  tree.Fill();

  event = 2;
  clones->Clear();
  new ((*clones)[0]) DemoTreeClone(3, 3.5f, "three");
  tree.Fill();

  tree.Write();
  file.Close();
}
