#include <ROOT/RNTuple.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <TBranch.h>
#include <TFile.h>
#include <TFree.h>
#include <TKey.h>
#include <TList.h>
#include <TNamed.h>
#include <TObjString.h>
#include <TROOT.h>
#include <TTree.h>

#include <algorithm>
#include <cassert>
#include <iostream>
#include <memory>
#include <string>
#include <string_view>

constexpr Long64_t wideStart = (1LL << 32) + 4096;
constexpr int paddingBytes = 8 * 1024 * 1024;

void generate(const char *path)
{
    TFile file((std::string(path) + "?reproducible=large.root").c_str(), "RECREATE", "", 0);
    assert(!file.IsZombie());
    TNamed early("early payload", "early title");
    file.WriteObject(&early, "early");
    auto *before = file.mkdir("before");
    TNamed lowChild("low child", "low title");
    before->WriteObject(&lowChild, "child");

    TTree tree("events", "");
    int value = 7;
    tree.Branch("value", &value, "value/I");
    assert(tree.Fill() > 0 && tree.FlushBaskets() > 0);

    // Move the terminal free segment, leaving a sparse logical gap.
    auto *terminal = dynamic_cast<TFree *>(file.GetListOfFree()->Last());
    assert(terminal && terminal->GetFirst() == file.GetEND());
    terminal->SetFirst(wideStart);
    terminal->SetLast(wideStart + (1 << 20));
    file.SetEND(wideStart);

    auto *after = file.mkdir("after");
    TNamed lateChild("late child", "late title");
    after->WriteObject(&lateChild, "child");
    value = -11;
    assert(tree.Fill() > 0 && tree.FlushBaskets() > 0);
    tree.Write();
}

void generatePadding(const char *path)
{
    TFile file(path, "RECREATE", "", 1);
    TObjString padding;
    auto &data = padding.String();
    data.Resize(paddingBytes);
    std::fill_n(&data[0], paddingBytes, '\0');
    assert(file.WriteObject(&padding, "padding") > 0);
}

void verify(const char *path, bool writer)
{
    TFile file(path, "READ");
    assert(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
    assert(file.GetEND() > wideStart && file.GetSize() == file.GetEND());
    auto *early = file.GetKey("early");
    auto *events = file.GetKey("events");
    assert(early && events && early->GetVersion() == 4 && events->GetVersion() == 1004);
    const std::unique_ptr<TTree> tree(file.Get<TTree>("events"));
    assert(tree && tree->GetEntries() == 2);
    auto *branch = tree->GetBranch("value");
    const auto first = branch->GetBasketSeek(0);
    const auto last = branch->GetBasketSeek(1);
    assert(first > 0 && first < wideStart && last >= wideStart);
    int value = 0;
    assert(tree->SetBranchAddress("value", &value) == 0);
    assert(tree->GetEntry(0) > 0 && value == 7);
    assert(tree->GetEntry(1) > 0 && value == -11);
    for (const auto label : {"before", "after"}) {
        auto *dir = file.GetDirectory(label);
        assert(dir);
        auto *key = dir->GetKey("child");
        const std::unique_ptr<TNamed> named(dir->Get<TNamed>("child"));
        const bool late = std::string_view(label) == "after";
        assert(key && named && std::string_view(named->GetName()) == (late ? "late child" : "low child"));
        assert(key->GetVersion() == (late ? 1004 : 4));
        std::cout << label << ' ' << dir->GetSeekDir() << ' ' << dir->GetSeekKeys() << ' '
                  << key->GetSeekKey() << ' ' << key->GetVersion() << '\n';
    }
    if (writer) {
        const auto *firstPadding = file.GetKey("padding", 1);
        const auto *lastPadding = file.GetKey("padding", 513);
        assert(firstPadding && firstPadding->GetVersion() == 4);
        assert(lastPadding && lastPadding->GetVersion() == 1004);
        const std::unique_ptr<TObjString> padding(file.Get<TObjString>("padding;513"));
        assert(padding && padding->GetString().Length() == paddingBytes);
        assert(padding->GetString()[0] == '\0' && padding->GetString()[paddingBytes - 1] == '\0');
        const auto *modernKey = file.GetKey("modern");
        assert(modernKey && modernKey->GetVersion() == 1004);
        const auto *anchor = file.Get<ROOT::RNTuple>("modern");
        assert(anchor && anchor->GetSeekHeader() < wideStart && anchor->GetSeekFooter() > wideStart);
        auto modern = ROOT::RNTupleReader::Open(*anchor);
        assert(modern->GetNEntries() == 2);
        auto modernValue = modern->GetView<std::int32_t>("value");
        assert(modernValue(0) == 14 && modernValue(1) == -22);
        std::cout << "modern " << modernKey->GetSeekKey() << ' ' << anchor->GetSeekHeader() << ' '
                  << anchor->GetSeekFooter() << '\n';
        assert(file.GetListOfKeys()->GetSize() == 518);
    } else {
        assert(file.GetListOfKeys()->GetSize() == 4);
    }
    std::cout << "file " << file.GetEND() << ' ' << file.GetSeekInfo() << ' ' << file.GetSeekKeys()
              << ' ' << first << ' ' << last << '\n';
}

int main(int argc, char **argv)
{
    assert(argc == 3 && gROOT->GetVersionInt() == 64004);
    const std::string_view mode(argv[1]);
    if (mode == "generate") generate(argv[2]);
    else if (mode == "generate-padding") generatePadding(argv[2]);
    else {
        assert(mode == "verify" || mode == "verify-writer");
        verify(argv[2], mode == "verify-writer");
    }
}
