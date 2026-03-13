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

  file.WriteObject(lookup, "lookup");
  file.Close();
}
