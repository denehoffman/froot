#include "Compression.h"
#include "TFile.h"
#include "TNamed.h"
#include "TString.h"

void generate_compressed_named() {
  const int compression =
      ROOT::CompressionSettings(ROOT::kZLIB, ROOT::RCompressionSetting::ELevel::kDefaultZLIB);
  TFile file(
      "tests/fixtures/data/compressed_named.root",
      "RECREATE",
      "",
      compression);

  TString title;
  for (int i = 0; i < 128; ++i) {
    title += "zlib payload ";
  }

  TNamed named("compressed", title.Data());
  named.Write();

  file.Close();
}
