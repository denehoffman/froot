#include "TFile.h"
#include "TLorentzVector.h"
#include "TTree.h"

void generate_tree_branch_object_lorentz() {
  TFile file("tests/fixtures/data/tree_branch_object_lorentz.root", "RECREATE");
  TTree tree("Events", "plain branch object lorentz vectors");

  Int_t event = 0;
  auto* final_state = new TLorentzVector();

  tree.Branch("event", &event, "event/I");
  tree.Bronch("FinalState", "TLorentzVector", &final_state, 32000, 0);

  event = 1;
  final_state->SetPxPyPzE(1.0, 2.0, 3.0, 4.0);
  tree.Fill();

  event = 2;
  final_state->SetPxPyPzE(-1.5, 0.5, 2.5, 5.5);
  tree.Fill();

  tree.Write();
  file.Close();
}
