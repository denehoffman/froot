#include <TDirectory.h>
#include <TBranch.h>
#include <TFile.h>
#include <TKey.h>
#include <TList.h>
#include <TROOT.h>
#include <TStreamerInfo.h>
#include <TString.h>
#include <TTree.h>

#include <cstdint>
#include <cstdlib>
#include <filesystem>
#include <initializer_list>
#include <iostream>
#include <memory>
#include <set>
#include <string>
#include <string_view>
#include <vector>

void require(bool condition, const char *message) {
    if (!condition) {
        std::cerr << message << '\n';
        std::exit(1);
    }
}

void write_tree(TDirectory &directory, const char *name, std::initializer_list<int> values) {
    TDirectory::TContext context(&directory);
    TTree tree(name, "");
    int value = 0;
    tree.Branch("x", &value, "x/I");
    for (int item : values) {
        value = item;
        require(tree.Fill() > 0, "fill tree");
    }
    require(tree.Write() > 0, "write tree");
}

void write_string(TDirectory &directory, std::string_view bytes) {
    TString text;
    text.Resize(static_cast<Ssiz_t>(bytes.size()));
    for (Ssiz_t index = 0; index < text.Length(); ++index)
        text[index] = bytes[index];
    require(directory.WriteObject(&text, "description") > 0, "write TString");
}

std::uint32_t word(const std::vector<unsigned char> &bytes, std::size_t at, unsigned width);

void generate(const std::string &path) {
    TFile file((path + "?reproducible=producer.root").c_str(), "RECREATE", "", 0);
    require(!file.IsZombie(), "create producer file");
    auto *top = file.mkdir("analysis");
    require(top != nullptr, "create top directory");
    auto *nested = top->mkdir("nested");
    require(nested != nullptr && top->mkdir("empty"), "create child directories");
    write_string(file, std::string_view("run\0alpha", 9));
    write_string(*nested, std::string_view("nested\xff", 7));
    write_tree(*nested, "events", {11});
    write_tree(*nested, "events", {70, 71});
    write_tree(*nested, "events", {80, 81, 82});
    write_tree(*nested, "edge", {});
    file.Close();
}

void check_values(TDirectory &directory, const char *selection, std::initializer_list<int> expected) {
    auto *tree = directory.Get<TTree>(selection);
    if (!tree || tree->GetEntries() != static_cast<Long64_t>(expected.size())) {
        std::cerr << "tree entry count for " << selection << '\n';
        std::exit(1);
    }
    int value = 0;
    require(tree->SetBranchAddress("x", &value) == 0, "find x branch");
    if (expected.size() != 0) {
        const auto seek = tree->GetBranch("x")->GetBasketSeek(0);
        std::vector<unsigned char> header(34);
        require(seek > 0 && !directory.GetFile()->ReadBuffer(reinterpret_cast<char *>(header.data()), seek, header.size()), "read basket key");
        const auto version = word(header, 4, 2);
        const auto parent = word(header, version > 1000 ? 30 : 22, 4);
        require(parent == directory.GetFile()->GetSeekDir(), "basket uses file-root parent");
        std::cout << "basket|" << selection << '|' << parent << '\n';
    }
    Long64_t index = 0;
    for (int item : expected) {
        require(tree->GetEntry(index++) > 0 && value == item, "tree entry value");
    }
    tree->ResetBranchAddresses();
}

void check_string(TDirectory &directory, std::string_view expected) {
    std::unique_ptr<TString> value(directory.Get<TString>("description"));
    require(value && std::string_view(value->Data(), value->Length()) == expected, "TString bytes");
}

std::uint32_t word(const std::vector<unsigned char> &bytes, std::size_t at, unsigned width) {
    std::uint32_t value = 0;
    for (unsigned index = 0; index < width; ++index)
        value = (value << 8) | bytes.at(at + index);
    return value;
}

void keys(TFile &file, TDirectory &directory, const char *path,
          const std::set<std::pair<std::string, short>> &expected) {
    std::set<std::pair<std::string, short>> actual;
    for (auto *object : *directory.GetListOfKeys()) {
        auto *key = dynamic_cast<TKey *>(object);
        require(key && actual.emplace(key->GetName(), key->GetCycle()).second, "unique enumerated key");
        require(key->GetSeekPdir() == directory.GetSeekDir(), "key parent");
        require(key->GetSeekKey() >= file.GetSeekDir() && key->GetSeekKey() + key->GetNbytes() <= file.GetEND(), "key extent");
        std::vector<unsigned char> raw(key->GetKeylen());
        require(!file.ReadBuffer(reinterpret_cast<char *>(raw.data()), key->GetSeekKey(), raw.size()), "read physical key");
        require(word(raw, 0, 4) == static_cast<unsigned>(key->GetNbytes())
             && word(raw, 4, 2) == static_cast<unsigned>(key->GetVersion())
             && word(raw, 6, 4) == static_cast<unsigned>(key->GetObjlen())
             && word(raw, 10, 4) == key->GetDatime().Get()
             && word(raw, 14, 2) == static_cast<unsigned>(key->GetKeylen())
             && word(raw, 16, 2) == static_cast<unsigned>(key->GetCycle()), "raw key fields match ROOT descriptor");
        std::cout << path << '|' << key->GetName() << '|' << key->GetClassName() << '|'
                  << key->GetCycle() << '|' << key->GetSeekKey() << '|' << key->GetSeekPdir() << '|'
                  << key->GetNbytes() << '|' << key->GetObjlen() << '|' << key->GetKeylen() << '\n';
    }
    require(actual == expected, "finalized directory inventory");
}

void verify(const char *path, bool producer) {
    TFile file(path);
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered), "open finalized, unrecovered ROOT file");
    require(static_cast<std::uintmax_t>(file.GetEND()) == std::filesystem::file_size(path), "file header EOF");
    const short latest = producer ? 3 : 8;
    const short earlier = producer ? 2 : 7;
    const short edge = producer ? 1 : 32767;
    auto *top = file.GetDirectory("analysis");
    require(top != nullptr, "top directory");
    auto *nested = top->GetDirectory("nested");
    auto *empty = top->GetDirectory("empty");
    require(nested && empty, "nested and empty directories");
    keys(file, file, "/", {{"analysis", 1}, {"description", 1}});
    keys(file, *top, "/analysis", {{"empty", 1}, {"nested", 1}});
    keys(file, *empty, "/analysis/empty", {});
    keys(file, *nested, "/analysis/nested",
         {{"description", 1}, {"edge", edge}, {"events", 1}, {"events", earlier}, {"events", latest}});
    auto *selected = nested->GetKey("events");
    require(selected && selected->GetCycle() == latest, "latest cycle");
    check_values(*nested, "events", {80, 81, 82});
    check_values(*nested, "events;1", {11});
    check_values(*nested, producer ? "events;2" : "events;7", {70, 71});
    auto *boundary = nested->GetKey("edge", edge);
    require(boundary && boundary->GetCycle() == edge, "exact boundary cycle in key inventory");
    check_values(*nested, "edge", {});
    check_string(file, std::string_view("run\0alpha", 9));
    check_string(*nested, std::string_view("nested\xff", 7));
    std::unique_ptr<TList> declarations(file.GetStreamerInfoList());
    require(declarations != nullptr, "finalized StreamerInfo");
    std::set<std::pair<std::string, int>> classes;
    for (auto *object : *declarations) {
        auto *info = dynamic_cast<TStreamerInfo *>(object);
        if (info) {
            require(classes.emplace(info->GetName(), info->GetClassVersion()).second, "one declaration per class version");
        }
    }
    require(classes.contains({"TTree", 20}) && classes.contains({"TLeafI", 1}), "tree declarations");
}

void check_budget_output(const char *path, std::string_view test) {
    TFile file(path, "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered), "open bounded writer output");
    require(static_cast<std::uintmax_t>(file.GetEND()) == std::filesystem::file_size(path), "bounded file EOF");
    if (test == "budget-strings") {
        const std::unique_ptr<TTree> tree(file.Get<TTree>("metadata"));
        require(tree && tree->GetEntries() == 512, "budget string entry count");
        TString *value = nullptr;
        require(tree->SetBranchAddress("text", &value) >= 0, "bind budget string branch");
        const std::string expected(512, 'q');
        for (int row = 0; row < 512; ++row) {
            require(tree->GetEntry(row) > 0 && value, "read budget string entry");
            require(std::string_view(value->Data(), value->Length()) == expected, "budget string value");
        }
        tree->ResetBranchAddresses();
        delete value;
    } else if (test == "budget-counted") {
        const std::unique_ptr<TTree> tree(file.Get<TTree>("counted"));
        require(tree && tree->GetEntries() == 512, "budget counted entry count");
        int count = 0;
        int values[64] = {};
        require(tree->SetBranchAddress("n", &count) == 0, "bind budget counter");
        require(tree->SetBranchAddress("values", values) == 0, "bind budget sequence");
        int expected = 0;
        for (int row = 0; row < 512; ++row) {
            const auto width = row < 200 ? 1 : 64;
            require(tree->GetEntry(row) > 0 && count == width, "read budget counted entry");
            for (int column = 0; column < width; ++column)
                require(values[column] == expected++, "budget counted value");
        }
    } else if (test == "budget-flush") {
        for (const char *name : {"first_object", "second_object"}) {
            const std::unique_ptr<TString> object(file.Get<TString>(name));
            require(object && object->Length() == 8192, "read independently flushed object");
            require(std::string_view(object->Data(), object->Length()) == std::string(8192, 'r'),
                    "independently flushed object value");
        }
        for (const char *name : {"first", "second"}) {
            const bool first = std::string_view(name) == "first";
            const auto rows = first ? 4001 : 10;
            const std::unique_ptr<TTree> tree(file.Get<TTree>(name));
            require(tree && tree->GetEntries() == rows, "independently flushed tree count");
            int value = 0;
            require(tree->SetBranchAddress("x", &value) == 0, "bind independently flushed tree");
            for (int row = 0; row < rows; ++row)
                require(tree->GetEntry(row) > 0 && value == (first ? (row == 4000 ? 27 : 17) : 23),
                        "independently flushed scalar value");
        }
    } else {
        const std::unique_ptr<TTree> tree(file.Get<TTree>("events"));
        require(tree && tree->GetEntries() == 32000, "budget scalar count");
        int value = 0;
        require(tree->SetBranchAddress("x", &value) == 0, "bind budget scalar branch");
        for (int row = 0; row < 32000; ++row)
            require(tree->GetEntry(row) > 0 && value == row, "budget scalar value");
        auto *branch = tree->GetBranch("x");
        require(branch && branch->GetWriteBasket() > 1, "budget split into smaller baskets");
    }
}

int main(int argc, char **argv) {
    require(argc == 3, "usage: verify generate|producer|output file");
    require(gROOT->GetVersionInt() == 64004, "ROOT 6.40.04 required");
    std::string_view mode(argv[1]);
    if (mode == "generate")
        generate(argv[2]);
    else if (mode.starts_with("budget-"))
        check_budget_output(argv[2], mode);
    else
        verify(argv[2], mode == "producer");
}
