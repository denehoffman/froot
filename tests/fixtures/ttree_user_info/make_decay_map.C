#include <TFile.h>
#include <TList.h>
#include <TMap.h>
#include <TObjString.h>
#include <TTree.h>

void make_decay_map(const char *path) {
    TFile file(path, "RECREATE", "", 0);
    auto *shared = new TObjString("pion");
    TObjString equal("pion"), first("parent"), second("other");
    shared->SetUniqueID(123);
    shared->SetBit(1u << 12);
    TList daughters;
    daughters.SetName("daughters");
    daughters.SetUniqueID(42);
    daughters.Add(shared, "leading");
    daughters.Add(&equal, "second");

    TTree tree("events", "");
    Int_t event = 5;
    tree.Branch("event", &event);
    auto *map = new TMap();
    map->SetName("DecayProductMap");
    map->SetUniqueID(71);
    map->Add(&first, &daughters);
    map->Add(&second, &daughters);
    auto *names = new TList();
    names->SetName("ParticleNameList");
    names->Add(shared, "alias");
    tree.GetUserInfo()->Add(map);
    tree.GetUserInfo()->Add(names);
    tree.GetUserInfo()->Add(shared, "outer");
    tree.Fill();
    tree.Write();
}
