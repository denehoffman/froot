#include <Compression.h>
#include <TBranch.h>
#include <TFile.h>
#include <TKey.h>
#include <TList.h>
#include <TLorentzVector.h>
#include <TROOT.h>
#include <TTree.h>
#include <TNamed.h>
#include <iostream>
#include <stdexcept>
#include <string>

constexpr int first_basket = 128;
constexpr int scalar_entries = first_basket + 4194318;
constexpr int record_entries = 800;

void require(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

int value(int row) { return row % 16 - 8; }

void generate(const char *path) {
    TFile file(path, "RECREATE", "", 101);
    require(!file.IsZombie(), "create zlib file");
    {
        TTree tree("events", "");
        int integer = 0;
        tree.Branch("value", &integer, "value/I", 20'000'000);
        for (int row = 0; row < scalar_entries; ++row) {
            integer = value(row);
            require(tree.Fill() > 0, "fill zlib scalar");
            if (row == first_basket - 1) tree.FlushBaskets();
        }
        require(tree.Write() > 0, "write scalar tree");
    }
    {
        TTree tree("records", "");
        TLorentzVector item;
        auto *address = &item;
        require(tree.Branch("p4", "TLorentzVector", &address, 100'000, 0), "book record branch");
        for (int row = 0; row < record_entries; ++row) {
            item.SetPxPyPzE(1., 2., 3., -4.);
            item.SetUniqueID(42);
            require(tree.Fill() > 0, "fill zlib record");
        }
        require(tree.Write() > 0 && file.WriteObject(&item, "p4") > 0, "write physics records");
    }
    {
        TTree tree("empty", "");
        int integer = 0;
        tree.Branch("value", &integer, "value/I");
        require(tree.Write() > 0, "write empty tree");
    }
    {
        TTree tree("auxiliary", "");
        int integer = 0;
        tree.Branch("value", &integer, "value/I");
        tree.GetUserInfo()->Add(new TNamed("example", "known ROOT auxiliary metadata"));
        require(tree.Write() > 0, "write tree with auxiliary metadata");
    }
}

void inventory(TFile &file, TTree &tree, TBranch &branch) {
    auto *key = file.GetKey(tree.GetName());
    require(key != nullptr, "missing tree key");
    std::cout << "tree " << tree.GetName() << ' ' << key->GetSeekKey() << ' ' << key->GetNbytes()
              << ' ' << key->GetKeylen() << ' ' << key->GetObjlen() << ' ' << tree.GetEntries() << '\n';
    std::cout << "totals " << tree.GetName() << ' ' << tree.GetTotBytes() << ' ' << tree.GetZipBytes()
              << ' ' << branch.GetTotBytes() << ' ' << branch.GetZipBytes() << '\n';
    for (int i = 0; i < branch.GetWriteBasket(); ++i) {
        std::cout << "basket " << tree.GetName() << ' ' << branch.GetBasketSeek(i) << ' '
                  << branch.GetBasketBytes()[i] << ' ' << branch.GetBasketEntry()[i] << ' '
                  << branch.GetBasketEntry()[i + 1] << '\n';
    }
}

void scalar(TFile &file, const char *name, int rows) {
    auto *tree = file.Get<TTree>(name);
    require(tree && tree->GetEntries() == rows, "scalar entry count");
    int integer = 0;
    require(tree->SetBranchAddress("value", &integer) == 0, "bind scalar");
    auto *branch = tree->GetBranch("value");
    for (int row = 0; row < rows; ++row) {
        require(branch->GetEntry(row) == sizeof(int) && integer == value(row), "scalar differs");
    }
    inventory(file, *tree, *branch);
}

void verify_particle(TLorentzVector *particle) {
    require(particle && particle->X() == 1. && particle->Y() == 2. && particle->Z() == 3.
            && particle->E() == -4. && particle->GetUniqueID() == 42, "physics value differs");
}

void object(TFile &file) {
    verify_particle(file.Get<TLorentzVector>("p4"));
    auto *key = file.GetKey("p4");
    require(key != nullptr, "missing object key");
    std::cout << "object p4 " << key->GetSeekKey() << ' ' << key->GetNbytes() << '\n';
}

void records(TFile &file) {
    auto *tree = file.Get<TTree>("records");
    require(tree && tree->GetEntries() == record_entries, "record entry count");
    TLorentzVector *item = nullptr;
    require(tree->SetBranchAddress("p4", &item) == 0, "bind record branches");
    auto *branch = tree->GetBranch("p4");
    for (int row = 0; row < record_entries; ++row) {
        require(branch->GetEntry(row) > 0, "read record entry");
        verify_particle(item);
    }
    tree->ResetBranchAddresses();
    delete item;
    inventory(file, *tree, *branch);
}

void verify(const char *path, const std::string &profile) {
    TFile file(path, "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "zlib file did not reopen normally");
    require(file.GetCompressionSettings() == 101, "zlib compression setting");
    std::cout << "streamer " << file.GetSeekInfo() << ' ' << file.GetNbytesInfo() << '\n';
    if (profile == "producer") {
        scalar(file, "events", scalar_entries);
        records(file);
        scalar(file, "empty", 0);
        scalar(file, "auxiliary", 0);
        require(file.Get<TTree>("auxiliary")->GetUserInfo()->GetEntries() == 1, "auxiliary metadata differs");
        object(file);
    } else if (profile == "scalar") {
        scalar(file, "events", 2000);
    } else if (profile == "records") {
        records(file);
    } else if (profile == "empty") {
        scalar(file, "empty", 0);
    } else if (profile == "object") {
        object(file);
    } else {
        throw std::runtime_error("unknown fixture profile");
    }
}

int main(int argc, char **argv) {
    require((argc == 3 || argc == 4) && std::string(gROOT->GetVersion()) == "6.40.04",
            "pinned ROOT 6.40.04 required");
    if (std::string(argv[1]) == "generate") generate(argv[2]);
    else verify(argv[2], argc == 4 ? argv[3] : "producer");
}
