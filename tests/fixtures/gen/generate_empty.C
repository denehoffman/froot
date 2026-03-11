#include "TFile.h"

void generate_empty() {
  TFile file("tests/fixtures/data/empty.root", "RECREATE");
  file.Write();
  file.Close();
}
