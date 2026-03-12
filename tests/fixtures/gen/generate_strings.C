#include "TFile.h"
#include "TTree.h"

#include <cstring>
#include <string>

namespace {

void set_label(char* label, std::size_t capacity, const std::string& value) {
  std::memset(label, 0, capacity);
  std::strncpy(label, value.c_str(), capacity - 1);
}

}  // namespace

void generate_strings() {
  TFile file("tests/fixtures/data/strings.root", "RECREATE");

  Int_t id = 0;
  char label[512] = {0};
  const std::string values[] = {
      "",
      "alpha",
      std::string(300, 'L'),
      "omega value",
  };

  TTree tree("Events", "string branches");
  tree.Branch("id", &id, "id/I");
  tree.Branch("label", label, "label/C");

  for (Int_t entry = 0; entry < 4; ++entry) {
    id = entry;
    set_label(label, sizeof(label), values[entry]);
    tree.Fill();
  }

  tree.Write();
  file.Close();
}
