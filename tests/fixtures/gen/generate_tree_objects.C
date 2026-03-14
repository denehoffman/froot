#include "TFile.h"
#include "TString.h"
#include "TTree.h"

class DemoTreeObject {
public:
  Double_t pt = 0.0;
  Double_t eta = 0.0;
  Double_t coords[2] = {0.0, 0.0};
  TString label;

  ClassDefNV(DemoTreeObject, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoTreeObject+;
#endif

void generate_tree_objects() {
  TFile file("tests/fixtures/data/tree_objects.root", "RECREATE");
  TTree tree("Events", "object branches");

  Int_t event = 0;
  auto *final_state = new DemoTreeObject();

  tree.Branch("event", &event, "event/I");
  tree.Branch("FinalState", &final_state, 32000, 0);

  event = 1;
  final_state->pt = 10.5;
  final_state->eta = -0.25;
  final_state->coords[0] = 1.0;
  final_state->coords[1] = 2.0;
  final_state->label = "first";
  tree.Fill();

  event = 2;
  final_state->pt = 20.5;
  final_state->eta = 0.75;
  final_state->coords[0] = 3.0;
  final_state->coords[1] = 4.0;
  final_state->label = "second";
  tree.Fill();

  tree.Write();
  file.Close();
}
