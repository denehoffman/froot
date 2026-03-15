#include "TFile.h"
#include "TObject.h"
#include "TString.h"
#include "TTree.h"

class DemoTObjectTreeObject : public TObject {
 public:
  Double_t pt = 0.0;
  Double_t eta = 0.0;
  TString label;

  ClassDef(DemoTObjectTreeObject, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoTObjectTreeObject+;
#endif

void generate_tree_tobject_objects() {
  TFile file("tests/fixtures/data/tree_tobject_objects.root", "RECREATE");
  TTree tree("Events", "tobject object branches");

  Int_t event = 0;
  auto *final_state = new DemoTObjectTreeObject();

  tree.Branch("event", &event, "event/I");
  tree.Branch("FinalState", &final_state, 32000, 0);

  event = 1;
  final_state->pt = 10.5;
  final_state->eta = -0.25;
  final_state->label = "first";
  tree.Fill();

  event = 2;
  final_state->pt = 20.5;
  final_state->eta = 0.75;
  final_state->label = "second";
  tree.Fill();

  tree.Write();
  file.Close();
}
