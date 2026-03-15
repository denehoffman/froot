#include "TFile.h"
#include "TString.h"
#include "TTree.h"
#include <vector>

#ifdef __CLING__
#pragma link C++ class DemoTreeStringVectorObject+;
#endif

class DemoTreeStringVectorObject {
 public:
  Int_t id = 0;
  std::vector<TString> items;
  TString label;

  ClassDefNV(DemoTreeStringVectorObject, 1);
};

void generate_tree_stl_tstring_object() {
  TFile file("tests/fixtures/data/tree_stl_tstring_object.root", "RECREATE");
  TTree tree("Events", "tree object branches with std::vector<TString>");

  Int_t event = 0;
  auto *final_state = new DemoTreeStringVectorObject();

  tree.Branch("event", &event, "event/I");
  tree.Branch("FinalState", &final_state, 32000, 0);

  event = 1;
  final_state->id = 101;
  final_state->items = {"red", "green"};
  final_state->label = "first";
  tree.Fill();

  event = 2;
  final_state->id = 202;
  final_state->items = {"blue", "violet", "gold"};
  final_state->label = "second";
  tree.Fill();

  tree.Write();
  file.Close();
}
