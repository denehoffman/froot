#include <TBranch.h>
#include <TFile.h>
#include <TKey.h>
#include <TList.h>
#include <TROOT.h>
#include <TString.h>
#include <TTree.h>

#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>

constexpr int first_basket = 128;
constexpr int rows = first_basket + 4'200'000;
constexpr int text_size = 8192;

void require(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

int value(int row) { return row % 16 - 8; }

char text_byte(int index) {
    constexpr unsigned char pattern[]{'A', 0, 0x80, 0xff, 'Z'};
    return static_cast<char>(pattern[index % sizeof(pattern)]);
}

void generate(const std::string &path) {
    TFile file((path + "?reproducible=events.root").c_str(), "RECREATE", "", 404);
    require(!file.IsZombie(), "create LZ4 file");
    {
        TTree tree("events", "");
        int sample = 0;
        tree.Branch("value", &sample, "value/I", 20'000'000);
        for (int row = 0; row < rows; ++row) {
            sample = value(row);
            require(tree.Fill() > 0, "fill LZ4 scalar");
            if (row + 1 == first_basket) require(tree.FlushBaskets() > 0, "flush first basket");
        }
        require(tree.Write() > 0, "write events tree");
    }
    TString description;
    description.Resize(text_size);
    for (int index = 0; index < text_size; ++index) description[index] = text_byte(index);
    require(file.WriteObject(&description, "description") > 0, "write compressed TString");
    const TString tiny("raw");
    require(file.WriteObject(&tiny, "tiny") > 0, "write raw fallback key");
    file.Close();
}

void key(TFile &file, const char *name) {
    auto *key = file.GetKey(name);
    require(key != nullptr, "file key");
    std::cout << "key " << name << ' ' << key->GetSeekKey() << ' ' << key->GetNbytes() << ' '
              << key->GetKeylen() << ' ' << key->GetObjlen() << '\n';
}

void verify(const char *path) {
    TFile file(path, "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "LZ4 file did not reopen normally");
    require(file.GetCompressionSettings() == 404, "LZ4 compression settings");
    std::unique_ptr<TList> streamers(file.GetStreamerInfoList());
    require(streamers && streamers->FindObject("TTree") != nullptr, "StreamerInfo readback");
    std::cout << "streamer " << file.GetSeekInfo() << ' ' << file.GetNbytesInfo() << '\n';
    key(file, "events");
    key(file, "description");
    key(file, "tiny");
    auto *tree = file.Get<TTree>("events");
    require(tree && tree->GetEntries() == rows, "event count");
    auto *branch = tree->GetBranch("value");
    int sample = 0;
    require(branch && tree->SetBranchAddress("value", &sample) == 0, "bind branch");
    for (int row = 0; row < rows; ++row)
        require(branch->GetEntry(row) == sizeof(int) && sample == value(row), "event value");
    require(branch->GetWriteBasket() == 2, "basket count");
    for (int index = 0; index < branch->GetWriteBasket(); ++index) {
        std::cout << "basket " << index << ' ' << branch->GetBasketSeek(index) << ' '
                  << branch->GetBasketBytes()[index] << ' ' << branch->GetBasketEntry()[index] << '\n';
    }
    std::unique_ptr<TString> description(file.Get<TString>("description"));
    require(description && description->Length() == text_size, "TString length");
    for (int index = 0; index < text_size; ++index)
        require((*description)[index] == text_byte(index), "TString byte");
    std::unique_ptr<TString> tiny(file.Get<TString>("tiny"));
    require(tiny && *tiny == "raw", "raw fallback");
}

int main(int argc, char **argv) {
    require(argc == 3 && std::string(gROOT->GetVersion()) == "6.40.04", "pinned ROOT 6.40.04");
    if (std::string(argv[1]) == "generate") generate(argv[2]);
    else verify(argv[2]);
}
