#include "TFile.h"
#include "TString.h"
#include "TTree.h"

class DemoTreePoint {
public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoTreePoint, 1);
};

class DemoTreeBase {
public:
  Int_t id = 0;
  TString note;

  ClassDefNV(DemoTreeBase, 1);
};

class DemoTreeComposite : public DemoTreeBase {
public:
  DemoTreePoint point;
  Bool_t flag = false;

  ClassDefNV(DemoTreeComposite, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoTreePoint+;
#pragma link C++ class DemoTreeBase+;
#pragma link C++ class DemoTreeComposite+;
#endif

void generate_tree_composite_objects() {
  TFile file("tests/fixtures/data/tree_composite_objects.root", "RECREATE");
  TTree tree("Events", "composite object branches");

  Int_t event = 0;
  auto* final_state = new DemoTreeComposite();

  tree.Branch("event", &event, "event/I");
  tree.Branch("FinalState", &final_state, 32000, 0);

  event = 1;
  final_state->id = 42;
  final_state->note = "base-one";
  final_state->point.x = -1.5;
  final_state->point.y = 9.25;
  final_state->flag = true;
  tree.Fill();

  event = 2;
  final_state->id = 77;
  final_state->note = "base-two";
  final_state->point.x = 3.5;
  final_state->point.y = -4.75;
  final_state->flag = false;
  tree.Fill();

  tree.Write();
  file.Close();
}
