void generate_tree_userinfo_maps() {
  TFile file("tests/fixtures/data/tree_userinfo_maps.root", "RECREATE");

  Int_t run = 0;
  Float_t weight = 0.0f;

  TTree tree("Events", "tree user info");
  tree.Branch("run", &run, "run/I");
  tree.Branch("weight", &weight, "weight/F");

  auto *info = tree.GetUserInfo();

  auto *name_to_value = new TMap();
  name_to_value->SetName("NameToValue");
  name_to_value->Add(new TObjString("alpha"), new TObjString("1"));
  name_to_value->Add(new TObjString("beta"), new TObjString("2"));
  info->Add(name_to_value);

  auto *nested = new TList();
  nested->SetName("Names");
  nested->Add(new TObjString("first"));
  nested->Add(new TObjString("second"));
  info->Add(nested);

  auto *mixed = new TMap();
  mixed->SetName("Mixed");
  auto *labels = new TList();
  labels->SetName("Labels");
  labels->Add(new TObjString("left"));
  labels->Add(new TObjString("right"));
  mixed->Add(new TObjString("labels"), labels);
  info->Add(mixed);

  for (Int_t i = 0; i < 3; ++i) {
    run = 10 + i;
    weight = 0.5f * (i + 1);
    tree.Fill();
  }

  tree.Write();
  file.Close();
}
