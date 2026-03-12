#include "TDatime.h"
#include "TFile.h"

void generate_unsupported_custom_streamer() {
  TFile file("tests/fixtures/data/unsupported_custom_streamer.root", "RECREATE");

  TDatime stamp(2026, 3, 12, 9, 15, 30);
  file.WriteObject(&stamp, "stamp");

  file.Close();
}
