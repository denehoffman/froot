#include "TFile.h"
#include "TString.h"
#include "TTree.h"
#include <vector>

class DemoUnsupportedTreePoint {
public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoUnsupportedTreePoint, 1);
};

class DemoUnsupportedTreeObject {
public:
  std::vector<DemoUnsupportedTreePoint> items;
  TString label;

  ClassDefNV(DemoUnsupportedTreeObject, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoUnsupportedTreePoint+;
#pragma link C++ class DemoUnsupportedTreeObject+;
#endif

void generate_tree_unsupported_objects() {
  TFile file("tests/fixtures/data/tree_unsupported_objects.root", "RECREATE");
  TTree tree("Events", "unsupported object branches");

  Int_t event = 0;
  auto *final_state = new DemoUnsupportedTreeObject();

  tree.Branch("event", &event, "event/I");
  tree.Branch("FinalState", &final_state, 32000, 0);

  event = 1;
  final_state->items = {
      DemoUnsupportedTreePoint{1.0, 2.0},
      DemoUnsupportedTreePoint{3.0, 4.0},
  };
  final_state->label = "first";
  tree.Fill();

  event = 2;
  final_state->items = {
      DemoUnsupportedTreePoint{5.0, 6.0},
  };
  final_state->label = "second";
  tree.Fill();

  tree.Write();
  file.Close();
}
