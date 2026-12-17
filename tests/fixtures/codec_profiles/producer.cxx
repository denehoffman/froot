#include <Compression.h>
#include <TBranch.h>
#include <TFile.h>
#include <TKey.h>
#include <TTree.h>

#include <iostream>
#include <stdexcept>
#include <string>

namespace {
constexpr int rows = 2048;
struct Codec {
    const char *name;
    ROOT::RCompressionSetting::EAlgorithm::EValues algorithm;
};
using Algorithm = ROOT::RCompressionSetting::EAlgorithm;
constexpr Codec codecs[] = {{"zlib", Algorithm::kZLIB}, {"lz4", Algorithm::kLZ4},
                            {"zstd", Algorithm::kZSTD}, {"lzma", Algorithm::kLZMA}};

void require(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

void write(const std::string &path) {
    TFile file((path + "?reproducible=payloads.root").c_str(), "RECREATE", "", 0);
    require(!file.IsZombie(), "create mixed-transport file");
    for (const auto &codec : codecs) {
        TTree tree(codec.name, codec.name);
        int value = 0;
        auto *branch = tree.Branch("value", &value, "value/I", 32'000);
        branch->SetCompressionSettings(ROOT::CompressionSettings(codec.algorithm, 5));
        for (int row = 0; row < rows; ++row) {
            value = row % 7;
            require(tree.Fill() > 0, "fill scalar row");
        }
        require(tree.FlushBaskets() > 0, "write compressed basket");
        require(tree.Write() > 0, "write raw tree key");
    }
}

void read(const std::string &path) {
    TFile file(path.c_str(), "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "mixed-transport file did not reopen normally");
    std::cout << "StreamerInfo " << file.GetSeekInfo() << ' ' << file.GetNbytesInfo() << '\n';
    for (const auto &codec : codecs) {
        auto *key = file.GetKey(codec.name);
        require(key && key->GetNbytes() - key->GetKeylen() == key->GetObjlen(), "read raw tree key");
        auto *tree = file.Get<TTree>(codec.name);
        require(tree && tree->GetEntries() == rows, "check tree entry count");
        auto *branch = tree->GetBranch("value");
        require(branch && branch->GetWriteBasket() == 1, "check branch basket count");
        std::cout << codec.name << ' ' << key->GetSeekKey() << ' ' << key->GetNbytes() << ' '
                  << branch->GetBasketSeek(0) << ' ' << branch->GetBasketBytes()[0] << '\n';
        int value = 0;
        require(tree->SetBranchAddress("value", &value) == TTree::kMatch, "bind scalar branch");
        for (int row = 0; row < rows; ++row) {
            require(tree->GetEntry(row) == sizeof(value), "read compressed row");
            require(value == row % 7, "verify scalar value");
        }
        tree->ResetBranchAddresses();
    }
}
} // namespace

int main(int argc, char **argv) {
    require(argc == 3, "usage: producer write|read path");
    const std::string mode(argv[1]);
    require(mode == "write" || mode == "read", "unknown producer mode");
    if (mode == "write") {
        write(argv[2]);
    } else {
        read(argv[2]);
    }
}
