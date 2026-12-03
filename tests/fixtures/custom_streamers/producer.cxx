#include "ExternalRecord.h"
#include <TBranch.h>
#include <TFile.h>
#include <TROOT.h>
#include <TStreamerInfo.h>
#include <TTree.h>
#include <bit>
#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <string>

void check(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

void fill(ExternalRecord &value, int row) {
    value.SetUniqueID(700 + row);
    value.SetBit(1u << 9);
    value.id = row * 13 - 37;
    value.energy = row == 3 ? -0.0 : row + 0.125;
    value.momentum.SetXYZ(row + 0.25, -row - 0.5, 100 + row);
    value.momentum.SetUniqueID(900 + row);
}

void compare(const ExternalRecord &value, int row) {
    ExternalRecord expected;
    fill(expected, row);
    const UInt_t status = ~(TObject::kIsOnHeap | TObject::kNotDeleted);
    check(value.GetUniqueID() == expected.GetUniqueID() &&
          value.TestBits(status) == expected.TestBits(status), "base differs");
    check(value.id == expected.id && std::bit_cast<std::uint64_t>(value.energy) ==
          std::bit_cast<std::uint64_t>(expected.energy), "scalars differ");
    check(value.momentum == expected.momentum &&
          value.momentum.TestBits(status) == expected.momentum.TestBits(status) &&
          value.momentum.GetUniqueID() == expected.momentum.GetUniqueID(), "nested vector differs");
}

int main(int argc, char **argv) {
    check(argc == 4 && std::string(gROOT->GetVersion()) == "6.40.04", "pinned ROOT required");
    const std::string mode = argv[1];
    if (mode == "generate") {
        TFile file(argv[2], "RECREATE", "", 0);
        ExternalRecord value;
        fill(value, 3);
        file.WriteObject(&value, "record");
        TTree tree("events", "");
        ExternalRecord *pointer = &value;
        tree.Branch("record", "ExternalRecord", &pointer, 1024, 0);
        for (int row = 0; row < 7; ++row) {
            fill(value, row);
            check(tree.Fill() > 0, "could not persist event");
            if (row % 3 == 2) tree.FlushBaskets();
        }
        tree.Write();
        file.Close();
        return 0;
    }
    TFile file(argv[2], "READ");
    check(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
          "file did not reopen normally");
    auto *list = file.GetStreamerInfoList();
    auto *info = dynamic_cast<TStreamerInfo *>(list->FindObject("ExternalRecord"));
    check(info && info->GetClassVersion() == FROOT_RECORD_VERSION &&
          info->GetCheckSum() == ExternalRecord::Class()->GetCheckSum(), "class declaration differs");
    std::cout << info->GetCheckSum() << '\n';
    auto *child = dynamic_cast<TStreamerInfo *>(list->FindObject("TVector3"));
    check(child && child->GetClassVersion() == 3 && child->GetCheckSum() == 0xabb6be1e,
          "child declaration differs");
    delete list;
    const std::string kind = argv[3];
    if (kind != "tree") {
        auto *record = file.Get<ExternalRecord>("record");
        check(record, "standalone record missing");
        compare(*record, 3);
    }
    if (kind != "object") {
        auto *tree = file.Get<TTree>("events");
        check(tree && tree->GetEntries() == 7, "events differ");
        auto *branch = tree->GetBranch("record");
        check(branch && std::string(branch->ClassName()) == "TBranchObject" &&
              branch->GetSplitLevel() == 0, "unexpected branch transport");
        ExternalRecord *value = nullptr;
        check(tree->SetBranchAddress("record", &value) >= 0, "could not bind branch");
        branch->SetAutoDelete(true);
        for (int row = 0; row < 7; ++row) {
            check(tree->GetEntry(row) > 0 && value, "could not read event");
            compare(*value, row);
        }
        tree->ResetBranchAddresses();
        delete value;
    }
}
