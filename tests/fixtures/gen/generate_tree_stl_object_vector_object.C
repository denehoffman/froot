#include "TFile.h"
#include "TString.h"
#include "TTree.h"
#include <vector>

#ifdef __CLING__
#pragma link C++ class DemoTreeVectorPoint+;
#pragma link C++ class DemoTreeObjectVectorObject+;
#endif

class DemoTreeVectorPoint {
 public:
  Double_t x = 0.0;
  Double_t y = 0.0;

  ClassDefNV(DemoTreeVectorPoint, 1);
};

class DemoTreeObjectVectorObject {
 public:
  Int_t id = 0;
  DemoTreeVectorPoint point;
  std::vector<DemoTreeVectorPoint> items;
  TString label;

  ClassDefNV(DemoTreeObjectVectorObject, 1);
};

void generate_tree_stl_object_vector_object() {
  TFile file("tests/fixtures/data/tree_stl_object_vector_object.root", "RECREATE");
  TTree tree("Events", "tree object branches with std::vector<object>");

  Int_t event = 0;
  auto *final_state = new DemoTreeObjectVectorObject();

  tree.Branch("event", &event, "event/I");
  tree.Branch("FinalState", &final_state, 32000, 0);

  event = 1;
  final_state->id = 111;
  final_state->point = DemoTreeVectorPoint{7.0, 8.0};
  final_state->items = {
      DemoTreeVectorPoint{1.0, 2.0},
      DemoTreeVectorPoint{3.0, 4.0},
  };
  final_state->label = "first";
  tree.Fill();

  event = 2;
  final_state->id = 222;
  final_state->point = DemoTreeVectorPoint{9.0, 10.0};
  final_state->items = {
      DemoTreeVectorPoint{5.0, 6.0},
  };
  final_state->label = "second";
  tree.Fill();

  tree.Write();
  file.Close();
}
