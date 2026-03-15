#include "TFile.h"
#include "TString.h"
#include "TTree.h"
#include <vector>

class DemoUnsupportedTreeObject {
public:
  std::vector<TString> items;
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
  final_state->items = {"one", "two"};
  final_state->label = "first";
  tree.Fill();

  event = 2;
  final_state->items = {"three", "four", "five"};
  final_state->label = "second";
  tree.Fill();

  tree.Write();
  file.Close();
}
