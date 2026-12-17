#include <TFile.h>
#include <TList.h>
#include <TMap.h>
#include <TNamed.h>
#include <TObjString.h>
#include <TTree.h>

void make_string_map(const char *path) {
    TFile file(path, "RECREATE", "", 0);
    TObjString shared("2212");
    TTree tree("events", "string map UserInfo");
    Int_t id = 7;
    tree.Branch("id", &id, "id/I");
    tree.Fill();

    auto *map = new TMap();
    map->SetName("PositionToPIDMap");
    map->SetOwnerKeyValue(true, false);
    map->Add(new TObjString("proton"), &shared);
    map->Add(new TObjString("target"), &shared);
    map->Add(new TObjString("missing"), static_cast<TObject *>(nullptr));
    tree.GetUserInfo()->Add(map);

    auto *mixed = new TMap();
    mixed->SetName("MixedMap");
    mixed->SetOwnerKeyValue(true, true);
    mixed->Add(new TObjString("key"), new TNamed("name", "title"));
    tree.GetUserInfo()->Add(mixed);

    auto *names = new TList();
    names->SetName("ParticleNameList");
    names->Add(&shared, "first");
    names->Add(&shared, "again");
    tree.GetUserInfo()->Add(names);

    tree.Write();
}
