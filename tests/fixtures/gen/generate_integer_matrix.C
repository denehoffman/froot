#include "TFile.h"
#include "TTree.h"

void generate_integer_matrix() {
  TFile file("tests/fixtures/data/integer_matrix.root", "RECREATE");

  Bool_t flag = false;
  Char_t i8v = 0;
  UChar_t u8v = 0;
  Short_t i16v = 0;
  UShort_t u16v = 0;
  Long64_t i64v = 0;
  ULong64_t u64v = 0;
  Bool_t bits[2] = {false, false};
  Short_t shorts[3] = {0, 0, 0};
  ULong64_t wide[2] = {0, 0};

  TTree tree("Events", "integer matrix");
  tree.Branch("flag", &flag, "flag/O");
  tree.Branch("i8v", &i8v, "i8v/B");
  tree.Branch("u8v", &u8v, "u8v/b");
  tree.Branch("i16v", &i16v, "i16v/S");
  tree.Branch("u16v", &u16v, "u16v/s");
  tree.Branch("i64v", &i64v, "i64v/L");
  tree.Branch("u64v", &u64v, "u64v/l");
  tree.Branch("bits", bits, "bits[2]/O");
  tree.Branch("shorts", shorts, "shorts[3]/S");
  tree.Branch("wide", wide, "wide[2]/l");

  for (Int_t entry = 0; entry < 3; ++entry) {
    flag = (entry % 2) == 0;
    i8v = static_cast<Char_t>(entry - 3);
    u8v = static_cast<UChar_t>(entry + 10);
    i16v = static_cast<Short_t>(entry - 1000);
    u16v = static_cast<UShort_t>(entry + 2000);
    i64v = static_cast<Long64_t>(entry) - 10000000000LL;
    u64v = 10000000000ULL + static_cast<ULong64_t>(entry);

    bits[0] = (entry % 2) == 0;
    bits[1] = entry == 2;

    shorts[0] = static_cast<Short_t>(entry);
    shorts[1] = static_cast<Short_t>(entry + 100);
    shorts[2] = static_cast<Short_t>(-entry - 1);

    wide[0] = 20000000000ULL + static_cast<ULong64_t>(entry);
    wide[1] = 30000000000ULL + static_cast<ULong64_t>(entry);

    tree.Fill();
  }

  tree.Write();
  file.Close();
}
