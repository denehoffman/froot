#include "TFile.h"
#include "TString.h"
#include "TTree.h"
#include <map>
#include <vector>

class DemoUnsupportedTreePoint {
public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoUnsupportedTreePoint, 1);
};

class DemoUnsupportedTreeObject {
public:
  std::vector<std::map<int, int>> items;
  TString label;

  ClassDefNV(DemoUnsupportedTreeObject, 1);
};

#ifdef __CLING__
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
      {{1, 2}, {3, 4}},
      {{5, 6}},
  };
  final_state->label = "first";
  tree.Fill();

  event = 2;
  final_state->items = {
      {{7, 8}},
  };
  final_state->label = "second";
  tree.Fill();

  tree.Write();
  file.Close();
}
