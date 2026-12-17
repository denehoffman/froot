#include <TFile.h>
#include <TList.h>
#include <TMap.h>
#include <TObjString.h>
#include <TTree.h>

// Different paths in the same map deliberately reach the same objects.
void make_mixed(const char *path) {
    TFile file(path, "RECREATE", "", 0);
    TObjString key1("name"), key2("children"), key3("nested");
    TObjString value("pion");
    value.SetUniqueID(121);
    TList list;
    list.SetName("items");
    list.Add(&value, "first");
    TMap nested;
    nested.SetName("inner");
    nested.Add(&key1, &value);
    list.Add(&nested, "second");

    TTree tree("events", "");
    Int_t id = 42;
    tree.Branch("id", &id);
    auto *mixed = new TMap();
    mixed->SetName("mixed");
    mixed->Add(&key1, &value);
    mixed->Add(&key2, &list);
    mixed->Add(&key3, &nested);
    tree.GetUserInfo()->Add(mixed);
    tree.Fill();
    tree.Write();
}
