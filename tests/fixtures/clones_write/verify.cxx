#include <TBranch.h>
#include <TClonesArray.h>
#include <TFile.h>
#include <TKey.h>
#include <TLorentzVector.h>
#include <TROOT.h>
#include <TStreamerInfo.h>
#include <TTree.h>
#include <TVector3.h>
#include <bit>
#include <cstdint>
#include <stdexcept>
#include <string>

void check(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

bool same(double a, double b) {
    return std::bit_cast<std::uint64_t>(a) == std::bit_cast<std::uint64_t>(b);
}

void compare_base(const TObject &expected, const TObject &actual) {
    const UInt_t persistent = ~(TObject::kIsOnHeap | TObject::kNotDeleted);
    check(expected.GetUniqueID() == actual.GetUniqueID(), "TObject ID differs");
    check(expected.TestBits(persistent) == actual.TestBits(persistent), "TObject status differs");
}

void compare(const TClonesArray &expected, const TClonesArray &actual) {
    compare_base(expected, actual);
    check(expected.GetClass() == actual.GetClass(), "contained class differs");
    check(std::string(expected.GetName()) == actual.GetName(), "array name differs");
    check(expected.LowerBound() == actual.LowerBound(), "lower bound differs");
    check(expected.GetEntriesFast() == actual.GetEntriesFast(), "serialized extent differs");
    check(expected.GetEntries() == actual.GetEntries(), "occupied count differs");
    check(!expected.CanBypassStreamer() && !actual.CanBypassStreamer(), "unexpected bypass");
    for (int slot = 0; slot < actual.GetEntriesFast(); ++slot) {
        const int index = actual.LowerBound() + slot;
        auto *left = expected.At(index);
        auto *right = actual.At(index);
        check(bool(left) == bool(right), "slot presence differs");
        if (!left) continue;
        compare_base(*left, *right);
        if (auto *p = dynamic_cast<TLorentzVector *>(left)) {
            auto *q = dynamic_cast<TLorentzVector *>(right);
            check(q && same(p->X(), q->X()) && same(p->Y(), q->Y()) &&
                  same(p->Z(), q->Z()) && same(p->E(), q->E()), "four-vector differs");
        } else {
            auto *v = dynamic_cast<TVector3 *>(left);
            auto *w = dynamic_cast<TVector3 *>(right);
            check(v && w && same(v->X(), w->X()) && same(v->Y(), w->Y()) &&
                  same(v->Z(), w->Z()), "three-vector differs");
        }
    }
}

void expect_class(TFile &file, const char *name, int version, UInt_t checksum) {
    auto *list = file.GetStreamerInfoList();
    auto *info = dynamic_cast<TStreamerInfo *>(list->FindObject(name));
    check(info && info->GetClassVersion() == version && info->GetCheckSum() == checksum,
          "output class declaration differs");
    delete list;
}

int main(int argc, char **argv) {
    check(argc == 7 && std::string(gROOT->GetVersion()) == "6.40.04", "pinned ROOT required");
    TFile source(argv[1], "READ");
    TFile output(argv[2], "READ");
    check(!source.IsZombie() && !output.IsZombie() && !output.TestBit(TFile::kRecovered),
          "output did not reopen normally");
    check(output.GetEND() == output.GetSize() && output.GetCompressionLevel() == 0,
          "file extent or compression differs");
    expect_class(output, "TClonesArray", 4, 0xb6c0ca63);
    expect_class(output, "TLorentzVector", 4, 0xe3dec1a1);
    expect_class(output, "TVector3", 3, 0xabb6be1e);
    expect_class(output, "TObject", 1, 0x901bc02d);
    const char *name = argv[4];
    if (std::string(argv[3]) == "object") {
        check(output.GetKey(name) && std::string(output.GetKey(name)->GetClassName()) == "TClonesArray",
              "standalone key type differs");
        auto *expected = source.Get<TClonesArray>(name);
        auto *actual = output.Get<TClonesArray>(name);
        check(expected && actual, "missing collection");
        compare(*expected, *actual);
        return 0;
    }

    auto *expected = source.Get<TTree>("events");
    auto *actual = output.Get<TTree>("events");
    const auto entries = std::stoll(argv[5]);
    check(expected && actual && actual->GetEntries() == entries, "event count differs");
    auto *branch = actual->GetBranch(name);
    check(branch && std::string(branch->ClassName()) == "TBranchObject" && branch->GetSplitLevel() == 0,
          "unexpected event transport");
    check(branch->GetWriteBasket() == std::stoi(argv[6]), "basket count differs");
    TClonesArray *left = nullptr;
    TClonesArray *right = nullptr;
    check(expected->SetBranchAddress(name, &left) >= 0 && actual->SetBranchAddress(name, &right) >= 0,
          "could not bind collections");
    expected->GetBranch(name)->SetAutoDelete(true);
    branch->SetAutoDelete(true);
    for (long long entry = 0; entry < entries; ++entry) {
        check(expected->GetEntry(entry) > 0 && actual->GetEntry(entry) > 0 && left && right,
              "could not read event with fresh arrays");
        compare(*left, *right);
    }
    expected->ResetBranchAddresses();
    actual->ResetBranchAddresses();
    delete left;
    delete right;
}
