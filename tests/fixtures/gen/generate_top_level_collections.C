#include "TFile.h"
#include "TList.h"
#include "TMap.h"
#include "TObjArray.h"
#include "TObjString.h"

void generate_top_level_collections() {
  TFile file("tests/fixtures/data/top_level_collections.root", "RECREATE");

  TObjString greeting("hello");
  file.WriteObject(&greeting, "greeting");

  auto *labels = new TList();
  labels->SetName("Labels");
  labels->Add(new TObjString("first"));
  labels->Add(new TObjString("second"));
  file.WriteObject(labels, "labels");

  auto *lookup = new TMap();
  lookup->SetName("Lookup");
  lookup->Add(new TObjString("alpha"), new TObjString("1"));

  auto *nested = new TList();
  nested->SetName("Nested");
  nested->Add(new TObjString("left"));
  nested->Add(new TObjString("right"));
  lookup->Add(new TObjString("nested"), nested);

  auto *bundle = new TObjArray();
  bundle->SetName("Bundle");
  bundle->Add(new TObjString("outer"));

  auto *bundle_labels = new TList();
  bundle_labels->SetName("BundleLabels");
  bundle_labels->Add(new TObjString("left"));
  bundle_labels->Add(new TObjString("right"));
  bundle->Add(bundle_labels);

  auto *inner = new TObjArray();
  inner->SetName("Inner");
  inner->Add(new TObjString("deep"));
  bundle->Add(inner);

  file.WriteObject(lookup, "lookup");
  file.WriteObject(bundle, "bundle");
  file.Close();
}
