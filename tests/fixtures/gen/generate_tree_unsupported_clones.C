#include "TClonesArray.h"
#include "TFile.h"
#include "TObject.h"
#include "TString.h"
#include "TTree.h"
#include <map>
#include <vector>

class DemoUnsupportedClone : public TObject {
public:
  std::vector<std::map<int, int>> items;
  TString label;

  DemoUnsupportedClone() = default;
  DemoUnsupportedClone(std::initializer_list<const char *> values, const char *name)
      : label(name) {
    int seed = 1;
    for (const char *ignored : values) {
      (void)ignored;
      items.push_back({{seed, seed + 1}});
      seed += 2;
    }
  }

  ClassDef(DemoUnsupportedClone, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoUnsupportedClone+;
#endif

void generate_tree_unsupported_clones() {
  TFile file("tests/fixtures/data/tree_unsupported_clones.root", "RECREATE");
  TTree tree("Events", "unsupported clones branches");

  Int_t event = 0;
  auto *clones = new TClonesArray("DemoUnsupportedClone");
  clones->BypassStreamer(kFALSE);

  tree.Branch("event", &event, "event/I");
  tree.Branch("clones", &clones, 32000, 0);

  event = 1;
  clones->Clear("C");
  new ((*clones)[0]) DemoUnsupportedClone({"one", "two"}, "first");
  new ((*clones)[1]) DemoUnsupportedClone({"three"}, "second");
  tree.Fill();

  event = 2;
  clones->Clear("C");
  new ((*clones)[0]) DemoUnsupportedClone({"four", "five", "six"}, "third");
  tree.Fill();

  tree.Write();
  file.Close();
}
