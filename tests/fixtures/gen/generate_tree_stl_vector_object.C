#include "TFile.h"
#include "TString.h"
#include "TTree.h"
#include <vector>

#ifdef __CLING__
#pragma link C++ class DemoTreeVectorObject+;
#endif

class DemoTreeVectorObject {
 public:
  Int_t id = 0;
  std::vector<int> items;
  TString label;

  ClassDefNV(DemoTreeVectorObject, 1);
};

void generate_tree_stl_vector_object() {
  TFile file("tests/fixtures/data/tree_stl_vector_object.root", "RECREATE");
  TTree tree("Events", "tree object branches with std::vector<int>");

  Int_t event = 0;
  auto *final_state = new DemoTreeVectorObject();

  tree.Branch("event", &event, "event/I");
  tree.Branch("FinalState", &final_state, 32000, 0);

  event = 1;
  final_state->id = 11;
  final_state->items = {1, 2};
  final_state->label = "first";
  tree.Fill();

  event = 2;
  final_state->id = 22;
  final_state->items = {3, 5, 8};
  final_state->label = "second";
  tree.Fill();

  tree.Write();
  file.Close();
}
