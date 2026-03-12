#include "Compression.h"
#include "TFile.h"
#include "TTree.h"
#include "TString.h"

void generate_codec_zlib() {
  const int compression =
      ROOT::CompressionSettings(ROOT::kZLIB, ROOT::RCompressionSetting::ELevel::kDefaultZLIB);
  TFile file("tests/fixtures/data/codec_zlib.root", "RECREATE", "", compression);

  Int_t i = 0;
  Float_t x = 0.0f;
  Double_t y = 0.0;
  Int_t arr[2] = {0, 0};

  TString title;
  for (int part = 0; part < 64; ++part) {
    title += "compressed flat primitives ";
  }

  TTree tree("Events", title.Data());
  tree.Branch("i", &i, "i/I");
  tree.Branch("x", &x, "x/F");
  tree.Branch("y", &y, "y/D");
  tree.Branch("arr", arr, "arr[2]/I");

  for (Int_t entry = 0; entry < 256; ++entry) {
    i = entry + 1;
    x = 0.5f + static_cast<Float_t>(entry);
    y = 10.0 + static_cast<Double_t>(entry);
    arr[0] = entry;
    arr[1] = entry + 10;
    tree.Fill();
  }

  tree.Write();
  file.Close();
}
