#include "Records.h"
#include <TBranch.h>
#include <TFile.h>
#include <TROOT.h>
#include <TStreamerInfo.h>
#include <TStreamerElement.h>
#include <TTree.h>
#include <bit>
#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <string>

ClassImp(RunBase)
ClassImp(HitPoint)
ClassImp(RunEvent)
ClassImp(FloatRecord)
ClassImp(Measurements)

void check(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

void fill(RunEvent &value, int row) {
    value.SetUniqueID(700 + row);
    value.SetBit(1u << 9);
    value.run = 100 - row;
    value.ordinal = row * 13 - 37;
    value.energy = row == 3 ? -0.0 : row + 0.125;
    value.point.SetUniqueID(900 + row);
    value.point.SetBit(1u << 8);
    value.point.channel = 0x80000000u + row;
    value.point.x = row + 0.25;
}

void compare(const RunEvent &value, int row) {
    RunEvent expected;
    fill(expected, row);
    const UInt_t status = ~(TObject::kIsOnHeap | TObject::kNotDeleted);
    check(value.GetUniqueID() == expected.GetUniqueID() &&
          value.TestBits(status) == expected.TestBits(status), "inherited TObject differs");
    check(value.run == expected.run && value.ordinal == expected.ordinal &&
          std::bit_cast<std::uint64_t>(value.energy) == std::bit_cast<std::uint64_t>(expected.energy),
          "inherited or derived scalar differs");
    check(value.point.GetUniqueID() == expected.point.GetUniqueID() &&
          value.point.TestBits(status) == expected.point.TestBits(status) &&
          value.point.channel == expected.point.channel && value.point.x == expected.point.x,
          "embedded point differs");
}

void fill(Measurements &value, int row) {
    value.SetUniqueID(100 + row);
    value.index = row - 123456;
    value.valid = row % 2 == 0;
    value.bins[1][2] = row + 6;
    value.first.x = row + 0.25;
    value.last.x = row + 0.75;
}

void compare(const Measurements &value, int row) {
    Measurements expected;
    fill(expected, row);
    check(value.GetUniqueID() == expected.GetUniqueID() && value.valid == expected.valid &&
          value.sign == expected.sign && value.mask == expected.mask &&
          value.charge == expected.charge && value.count == expected.count &&
          value.index == expected.index && value.flags == expected.flags &&
          value.delta == expected.delta && value.event == expected.event &&
          std::bit_cast<std::uint32_t>(value.weight) == std::bit_cast<std::uint32_t>(expected.weight) &&
          value.energy == expected.energy, "measurement scalar differs");
    check(value.first.x == expected.first.x && value.last.x == expected.last.x,
          "nested measurement differs");
    check(value.single[0] == expected.single[0], "singleton array differs");
    for (int i = 0; i < 3; ++i) {
        check(value.edges[i] == expected.edges[i] && value.cuts[i] == expected.cuts[i],
              "array member differs");
        for (int j = 0; j < 2; ++j)
            check(value.bins[j][i] == expected.bins[j][i], "array order differs");
    }
}

void measurements(const char *path, bool generate) {
    if (generate) {
        TFile file(path, "RECREATE", "", 0);
        Measurements value;
        fill(value, 3);
        file.WriteObject(&value, "sample");
        TTree tree("events", "");
        Measurements *pointer = &value;
        tree.BranchOld("sample", "Measurements", &pointer, 1024, 0);
        for (int row = 0; row < 7; ++row) {
            fill(value, row);
            check(tree.Fill() > 0, "could not persist measurements");
            if (row % 3 == 2) tree.FlushBaskets();
        }
        tree.Write();
        file.Close();
        return;
    }
    TFile file(path, "READ");
    check(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
          "measurement file did not reopen normally");
    auto *list = file.GetStreamerInfoList();
    auto *info = dynamic_cast<TStreamerInfo *>(list->FindObject("Measurements"));
    check(info && info->GetClassVersion() == Measurements::Class()->GetClassVersion() &&
          info->GetCheckSum() == Measurements::Class()->GetCheckSum(), "measurement dictionary differs");
    std::cout << info->GetCheckSum() << '\n';
    for (auto *item : *info->GetElements()) {
        auto *e = dynamic_cast<TStreamerElement *>(item);
        std::cout << e->GetName() << ' ' << e->GetTypeName() << ' ' << e->GetType() << ' '
                  << e->GetSize() << ' ' << e->GetArrayLength() << ' ' << e->GetArrayDim()
                  << ' ' << e->GetMaxIndex(0) << ' ' << e->GetMaxIndex(1) << '\n';
    }
    delete list;
    auto *record = file.Get<Measurements>("sample");
    check(record, "measurement object missing");
    compare(*record, 3);
    auto *tree = file.Get<TTree>("events");
    check(tree && tree->GetEntries() == 7, "measurement entries differ");
    Measurements *value = nullptr;
    check(tree->SetBranchAddress("sample", &value) >= 0, "could not bind sample");
    for (int row = 0; row < 7; ++row) {
        check(tree->GetEntry(row) > 0 && value, "could not read sample");
        compare(*value, row);
    }
    tree->ResetBranchAddresses();
    delete value;
}

int main(int argc, char **argv) {
    check(argc == 4 && std::string(gROOT->GetVersion()) == "6.40.04", "pinned ROOT required");
    if (std::string(argv[3]) == "measurements") {
        measurements(argv[2], std::string(argv[1]) == "generate");
        return 0;
    }
    if (std::string(argv[1]) == "generate") {
        TFile file(argv[2], "RECREATE", "", 0);
        RunEvent value;
        fill(value, 3);
        file.WriteObject(&value, "record");
        FloatRecord standalone;
        standalone.value = 1.25f;
        file.WriteObject(&standalone, "unsupported");  // Preserve the original key name.
        TTree tree("events", "");
        RunEvent *pointer = &value;
        tree.BranchOld("record", "RunEvent", &pointer, 1024, 0);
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
    for (auto *expected : {RunEvent::Class(), RunBase::Class(), HitPoint::Class()}) {
        auto *info = dynamic_cast<TStreamerInfo *>(list->FindObject(expected->GetName()));
        check(info && info->GetClassVersion() == expected->GetClassVersion() &&
              info->GetCheckSum() == expected->GetCheckSum(), "class declaration differs");
        std::cout << expected->GetName() << ' ' << info->GetClassVersion() << ' '
                  << info->GetCheckSum() << ' ' << expected->Size() << '\n';
    }
    delete list;
    const std::string kind = argv[3];
    if (kind != "tree") {
        auto *record = file.Get<RunEvent>("record");
        check(record, "standalone record missing");
        compare(*record, 3);
    }
    if (kind != "object") {
        auto *tree = file.Get<TTree>("events");
        check(tree && tree->GetEntries() == 7, "events differ");
        auto *branch = tree->GetBranch("record");
        check(branch && std::string(branch->ClassName()) == "TBranchObject" &&
              branch->GetSplitLevel() == 0, "unexpected branch transport");
        RunEvent *value = nullptr;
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
