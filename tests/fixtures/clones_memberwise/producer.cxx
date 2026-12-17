#include <TBranch.h>
#include <TClonesArray.h>
#include <TFile.h>
#include <TKey.h>
#include <TLorentzVector.h>
#include <TROOT.h>
#include <TStreamerInfo.h>
#include <TTree.h>
#include <TVector3.h>
#include <fstream>
#include <stdexcept>
#include <string>

constexpr int lengths[] = {0, 3, 1, 5, 0, 2, 4, 1, 0};

struct Array : TClonesArray {
    explicit Array(const char *name) : TClonesArray(name, 100) {}
    void lower(int bound) { fLowerBound = bound; }
};

void require(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

void fill(Array &array, bool four, int entry, int count) {
    array.lower(0);
    array.Clear("C");
    array.BypassStreamer(true);
    array.SetName(entry % 2 ? "dense-\xff-name" : "empty-dense");
    array.SetUniqueID(50 + entry);
    array.SetBit(1u << 8);
    for (int slot = 0; slot < count; ++slot) {
        double x = entry * 100 + slot + 0.25;
        TObject *object = four
            ? static_cast<TObject *>(new (array[slot]) TLorentzVector(x, -x, x + 0.5, x + 10.))
            : static_cast<TObject *>(new (array[slot]) TVector3(x, -x, x + 0.5));
        object->SetUniqueID(entry * 1000 + slot);
    }
    array.lower(-3);
}

void verify(const TClonesArray &array, bool four, int entry, int count) {
    require(array.IsA()->GetClassVersion() == 4 && array.CanBypassStreamer(), "not a bypass array");
    require(array.GetClass() == (four ? TLorentzVector::Class() : TVector3::Class()) &&
            array.GetClass()->GetClassVersion() == (four ? 4 : 3), "element declaration differs");
    require(array.GetEntriesFast() == count && array.GetEntries() == count &&
            array.LowerBound() == -3, "collection extent or lower bound differs");
    require(array.GetUniqueID() == 50u + entry && array.TestBit(1u << 8) &&
            std::string(array.GetName()) == (entry % 2 ? "dense-\xff-name" : "empty-dense"),
            "collection properties differ");
    for (int slot = 0; slot < count; ++slot) {
        auto *object = array.At(slot - 3);
        double x = entry * 100 + slot + 0.25;
        require(object && object->GetUniqueID() == entry * 1000u + slot, "slot order or ID differs");
        if (four) {
            const auto &value = static_cast<const TLorentzVector &>(*object);
            require(value.X() == x && value.Y() == -x && value.Z() == x + 0.5 &&
                    value.E() == x + 10., "four-vector differs");
        } else {
            const auto &value = static_cast<const TVector3 &>(*object);
            require(value.X() == x && value.Y() == -x && value.Z() == x + 0.5, "three-vector differs");
        }
    }
}

int main(int argc, char **argv) {
    require(argc == 3 && std::string(gROOT->GetVersion()) == "6.40.04", "pinned ROOT required");
    if (std::string(argv[1]) == "generate") {
        TFile file(argv[2], "RECREATE", "", 0);
        Array four("TLorentzVector"), three("TVector3");
        fill(four, true, 1, 4);
        fill(three, false, 1, 4);
        file.WriteObject(static_cast<TClonesArray *>(&four), "p4s");
        file.WriteObject(static_cast<TClonesArray *>(&three), "v3s");
        TTree tree("events", "");
        TClonesArray *p4 = &four, *v3 = &three;
        require(tree.Branch("p4s", "TClonesArray", &p4, 1024, 0) &&
                tree.Branch("v3s", "TClonesArray", &v3, 1024, 0), "branch creation failed");
        // ROOT may change the bypass setting during branch creation.
        // fill() sets it after creation and before every serialized entry.
        for (int entry = 0; entry < 9; ++entry) {
            fill(four, true, entry, lengths[entry]);
            fill(three, false, entry, lengths[entry]);
            require(tree.Fill() > 0, "fill failed");
            if (entry % 3 == 2) tree.FlushBaskets();
        }
        tree.Write();
        file.Close();
        return 0;
    }

    TFile file(argv[2], "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "file did not reopen normally");
    auto *four = file.Get<TClonesArray>("p4s");
    auto *three = file.Get<TClonesArray>("v3s");
    require(four && three, "missing standalone collection");
    verify(*four, true, 1, 4);
    verify(*three, false, 1, 4);
    auto *tree = file.Get<TTree>("events");
    require(tree && tree->GetEntries() == 9, "event count differs");
    TClonesArray *p4 = nullptr, *v3 = nullptr;
    require(tree->SetBranchAddress("p4s", &p4) >= 0 &&
            tree->SetBranchAddress("v3s", &v3) >= 0, "branch binding failed");
    for (const char *name : {"p4s", "v3s"}) {
        auto *branch = tree->GetBranch(name);
        require(branch && std::string(branch->ClassName()) == "TBranchObject" &&
                branch->GetSplitLevel() == 0, "event transport differs");
        branch->SetAutoDelete(true);
    }
    for (int entry = 0; entry < 9; ++entry) {
        require(tree->GetEntry(entry) > 0 && p4 && v3, "event read failed");
        verify(*p4, true, entry, lengths[entry]);
        verify(*v3, false, entry, lengths[entry]);
    }
    tree->ResetBranchAddresses();
    delete p4;
    delete v3;

    std::ofstream inventory("inventory.txt");
    auto *classes = file.GetStreamerInfoList();
    for (auto *type : {TClonesArray::Class(), TLorentzVector::Class(), TVector3::Class()}) {
        auto *info = dynamic_cast<TStreamerInfo *>(classes->FindObject(type->GetName()));
        require(info && info->GetClassVersion() == type->GetClassVersion() &&
                info->GetCheckSum() == type->GetCheckSum(), "StreamerInfo differs");
        inventory << "class " << type->GetName() << ' ' << info->GetClassVersion() << ' '
                  << info->GetCheckSum() << '\n';
    }
    delete classes;
    for (const char *name : {"p4s", "v3s"}) {
        auto *key = file.GetKey(name);
        inventory << "key " << name << ' ' << key->GetSeekKey() << ' '
                  << key->GetKeylen() << ' ' << key->GetObjlen() << '\n';
        auto *branch = tree->GetBranch(name);
        for (int index = 0; index < branch->GetWriteBasket(); ++index) {
            inventory << "basket " << name << ' ' << branch->GetBasketSeek(index) << ' '
                      << branch->GetBasketBytes()[index] << ' ' << branch->GetBasketEntry()[index]
                      << ' ' << branch->GetBasketEntry()[index + 1] << '\n';
        }
    }
}
