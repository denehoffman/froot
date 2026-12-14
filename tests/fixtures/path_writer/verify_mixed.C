#include <TClonesArray.h>
#include <TFile.h>
#include <TLorentzVector.h>
#include <TList.h>
#include <TMap.h>
#include <TObjString.h>
#include <TTree.h>
#include <TVector3.h>
#undef NDEBUG
#include <cassert>
#include <string>

void verify_mixed(const char *directory) {
    const std::string prefix = std::string(directory) + "/";
    TFile mixed((prefix + "mixed-skim.root").c_str());
    for (const auto *name : {"events", "selected"}) {
        auto *tree = mixed.Get<TTree>(name);
        assert(tree && tree->GetEntries() == 4);
        TLorentzVector *p4 = nullptr;
        double y;
        assert(tree->SetBranchAddress("p4", &p4) == 0);
        assert(tree->SetBranchAddress("y", &y) == 0);
        for (int i = 0; i < 4; ++i) {
            assert(tree->GetEntry(i) > 0 && y == 2*i + .25);
            assert(p4 && p4->E() == 2*i + 10. && p4->X() == 2*i + .125);
            assert(p4->GetUniqueID() == 2*i + 7);
        }
        tree->ResetBranchAddresses();
        delete p4;
    }
    TFile metadata((prefix + "mixed-info.root").c_str());
    auto *user = metadata.Get<TTree>("events")->GetUserInfo();
    auto *outer = dynamic_cast<TMap *>(user->FindObject("mixed"));
    assert(outer && outer->GetSize() == 3);
    auto *inner = dynamic_cast<TMap *>(outer->GetValue("nested"));
    auto *items = dynamic_cast<TList *>(outer->GetValue("children"));
    auto *value = dynamic_cast<TObjString *>(outer->GetValue("name"));
    assert(inner && items && value && value->GetUniqueID() == 121);
    assert(inner->GetValue("name") == value && items->At(0) == value && items->At(1) == inner);
    assert(std::string(items->FirstLink()->GetOption()) == "first");
    assert(std::string(items->LastLink()->GetOption()) == "second");

    TFile decay((prefix + "decay-skim.root").c_str());
    auto *info = decay.Get<TTree>("events")->GetUserInfo();
    auto *map = dynamic_cast<TMap *>(info->FindObject("DecayProductMap"));
    auto *names = dynamic_cast<TList *>(info->FindObject("ParticleNameList"));
    assert(map && names && map->GetUniqueID() == 71);
    auto *products = dynamic_cast<TList *>(map->GetValue("parent"));
    assert(products && products->GetUniqueID() == 42 && products == map->GetValue("other"));
    assert(info->At(2) == products->At(0));
    assert(products->At(0) == names->At(0) && products->At(0) != products->At(1));
    assert(products->At(0)->GetUniqueID() == 123 && products->At(0)->TestBit(1u << 12));

    TFile collections((prefix + "collections.root").c_str());
    for (const auto *name : {"forward", "reverse"}) {
        auto *tree = collections.Get<TTree>(name);
        assert(tree && tree->GetEntries() == 35);
        auto *info = tree->GetUserInfo();
        auto *map = dynamic_cast<TMap *>(info->FindObject("PositionToPIDMap"));
        auto *list = dynamic_cast<TList *>(info->FindObject("ParticleNameList"));
        assert(map && list && map->GetSize() == 3 && list->GetSize() == 2);
        auto *shared = dynamic_cast<TObjString *>(map->GetValue("proton"));
        assert(shared && shared->GetString() == "2212");
        assert(map->GetValue("target") == shared && map->GetValue("missing") == nullptr);
        assert(list->At(0) == shared && list->At(1) == shared);
        assert(std::string(list->FirstLink()->GetOption()) == "first");
        assert(std::string(list->LastLink()->GetOption()) == "again");
    }
    for (bool sparse : {true, false}) {
        TFile file((prefix + (sparse ? "sparse-skim.root" : "memberwise-skim.root")).c_str());
        auto *tree = file.Get<TTree>("events");
        assert(tree && tree->GetEntries() == 9);
        auto *empty = file.Get<TTree>("empty");
        assert(empty && empty->GetEntries() == 0 && empty->GetBranch("p4s") && empty->GetBranch("v3s"));
        TClonesArray *p4 = nullptr, *v3 = nullptr;
        assert(tree->SetBranchAddress("p4s", &p4) == 0);
        assert(tree->SetBranchAddress("v3s", &v3) == 0);
        // Recreate the arrays on each entry, including previously occupied holes.
        tree->GetBranch("p4s")->SetAutoDelete(true);
        tree->GetBranch("v3s")->SetAutoDelete(true);
        const int lengths[] = {0,3,1,5,0,2,4,1,0};
        const int extents[] = {0,3,4,8,4,5,2,6,0};
        const int masks[] = {0,7,5,5,10,0,3,1,0};
        for (int i = 0; i < 9; ++i) {
            assert(tree->GetEntry(i) > 0 && p4 && v3);
            const int n = sparse ? extents[i] : lengths[i];
            for (auto *array : {p4, v3}) {
                assert(array->LowerBound() == -3 && !array->CanBypassStreamer());
                assert(array->GetEntriesFast() == n);
            }
            for (int j = 0; j < n; ++j) {
                auto *p = dynamic_cast<TLorentzVector *>(p4->At(j-3));
                auto *v = dynamic_cast<TVector3 *>(v3->At(j-3));
                const bool present = !sparse || (masks[i] & (1 << j));
                assert(bool(p) == present && bool(v) == present);
                if (present) {
                    const double x = i*100 + j + .25;
                    assert(p->E() == x+10 && v->X() == x);
                }
            }
        }
        tree->ResetBranchAddresses();
        delete p4;
        delete v3;
    }
}
