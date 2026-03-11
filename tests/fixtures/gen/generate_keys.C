#include "TFile.h"
#include "TNamed.h"

void generate_keys() {
  TFile file("tests/fixtures/data/keys.root", "RECREATE");

  TNamed first("dup", "first cycle");
  first.Write();

  TNamed second("dup", "second cycle");
  second.Write();

  TNamed unique("unique", "standalone");
  unique.Write();

  file.Close();
}
