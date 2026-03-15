#include <TClonesArray.h>
#include <TFile.h>
#include <TLorentzVector.h>
#include <TTree.h>

void generate_tree_clones_lorentz() {
  TFile file("tests/fixtures/data/tree_clones_lorentz.root", "RECREATE");
  TTree tree("Events", "Events");

  auto* clones = new TClonesArray("TLorentzVector");
  tree.Branch("clones", &clones, 32000, 0);

  clones->Clear("C");
  new ((*clones)[0]) TLorentzVector(1.0, 2.0, 3.0, 4.0);
  new ((*clones)[1]) TLorentzVector(-1.5, 0.5, 2.5, 5.5);
  tree.Fill();

  clones->Clear("C");
  new ((*clones)[0]) TLorentzVector(0.25, -0.5, 1.25, 2.0);
  tree.Fill();

  tree.Write();
  file.Close();
}
