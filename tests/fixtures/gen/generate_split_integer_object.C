#include "TFile.h"
#include "TTree.h"

class DemoSplitIntegerInner {
public:
  Bool_t bits[2] = {false, false};
  ULong64_t wide[2] = {0, 0};

  ClassDefNV(DemoSplitIntegerInner, 1);
};

class DemoSplitInteger {
public:
  Bool_t flag = false;
  Short_t i16v = 0;
  UShort_t u16v = 0;
  Long64_t i64v = 0;
  ULong64_t u64v = 0;
  DemoSplitIntegerInner inner;

  ClassDefNV(DemoSplitInteger, 1);
};

#ifdef __CLING__
#pragma link C++ class DemoSplitIntegerInner+;
#pragma link C++ class DemoSplitInteger+;
#endif

void generate_split_integer_object() {
  TFile file("tests/fixtures/data/split_integer_object.root", "RECREATE");

  DemoSplitInteger value;
  TTree tree("Events", "split integer object layout");
  tree.Branch("value", "DemoSplitInteger", &value, 32000, 99);

  for (Int_t entry = 0; entry < 3; ++entry) {
    value.flag = (entry % 2) == 0;
    value.i16v = static_cast<Short_t>(entry - 1000);
    value.u16v = static_cast<UShort_t>(entry + 2000);
    value.i64v = static_cast<Long64_t>(entry) - 10000000000LL;
    value.u64v = 10000000000ULL + static_cast<ULong64_t>(entry);

    value.inner.bits[0] = (entry % 2) == 0;
    value.inner.bits[1] = entry == 2;
    value.inner.wide[0] = 20000000000ULL + static_cast<ULong64_t>(entry);
    value.inner.wide[1] = 30000000000ULL + static_cast<ULong64_t>(entry);

    tree.Fill();
  }

  tree.Write();
  file.Close();
}
