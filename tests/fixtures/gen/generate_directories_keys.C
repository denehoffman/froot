#include "TDirectory.h"
#include "TFile.h"
#include "TNamed.h"

void generate_directories_keys() {
  TFile file("tests/fixtures/data/directories_keys.root", "RECREATE");

  TNamed top("top", "root level");
  top.Write();

  TDirectory *dir = file.mkdir("dir", "dir title");
  dir->cd();

  TNamed inside("inside", "inside dir");
  inside.Write();

  TNamed nested_first("dup", "first nested cycle");
  nested_first.Write();

  TNamed nested_second("dup", "second nested cycle");
  nested_second.Write();

  TDirectory *sub = dir->mkdir("sub", "subdir title");
  sub->cd();

  TNamed deep("deep", "deep value");
  deep.Write();

  TNamed deep_first("dup", "deep first cycle");
  deep_first.Write();

  TNamed deep_second("dup", "deep second cycle");
  deep_second.Write();

  file.cd();
  file.Close();
}
