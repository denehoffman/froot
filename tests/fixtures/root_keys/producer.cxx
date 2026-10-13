// ROOT is an independent development oracle, never a runtime dependency.
#include <TFile.h>
#include <TKey.h>
#include <TNamed.h>
#include <TH1D.h>
#include <TROOT.h>
#include <TIterator.h>
#include <TDirectoryFile.h>
#include <memory>
#include <vector>
#include <TString.h>
#include <fstream>
#include <stdexcept>
#include <string>

void verify(const std::string &path, bool empty) {
    TFile file(path.c_str(), "READ");
    if (file.IsZombie() || file.TestBit(TFile::kRecovered)) throw std::runtime_error("invalid finalized fixture");
    if (file.GetListOfKeys()->GetSize() != (empty ? 0 : 4)) throw std::runtime_error("wrong key count");
    if (!empty) {
        auto first = file.Get<TNamed>("same;1");
        auto second = file.Get<TNamed>("same;2");
        auto histogram = file.Get<TH1D>("histogram");
        auto long_title = file.Get<TNamed>("long_title");
        if (!first || std::string(first->GetTitle()) != "first title" ||
            !second || std::string(second->GetTitle()) != "second title" ||
            !histogram || histogram->GetBinContent(2) != 3.5 ||
            !long_title || std::string(long_title->GetTitle()) != std::string(300, 'x'))
            throw std::runtime_error("ROOT readback differs");
        if (file.GetKey("same", 2)->GetCycle() != 2 || file.GetKey("same", 2)->GetKeep() != 1)
            throw std::runtime_error("kept key cycle/status differs");
    }
}

std::string hex(const char *text) {
    const char *digits = "0123456789abcdef";
    std::string result;
    for (const auto *at = reinterpret_cast<const unsigned char *>(text); *at; ++at) {
        result += digits[*at >> 4]; result += digits[*at & 15];
    }
    return result;
}

void directory_inventory(TDirectoryFile &directory, std::ostream &inventory) {
    inventory << "directory\t" << directory.GetSeekDir() << '\t' << directory.GetSeekParent()
              << '\t' << directory.GetSeekKeys() << '\t' << directory.GetNbytesKeys()
              << '\t' << directory.GetListOfKeys()->GetSize() << '\n';
    TIter next(directory.GetListOfKeys());
    while (auto key = dynamic_cast<TKey *>(next())) {
        // ROOT presents TDirectoryFile after reading the stored TDirectory label.
        // Read the physical TString with ROOT's byte reader to preserve the raw label.
        std::vector<char> physical(key->GetKeylen());
        if (directory.GetFile()->ReadBuffer(physical.data(), key->GetSeekKey(), key->GetKeylen()))
            throw std::runtime_error("physical key readback failed");
        char *at = physical.data() + 26; // admitted key version 4, 32-bit positions
        TString stored_class;
        stored_class.ReadBuffer(at);
        inventory << "key\t" << directory.GetSeekDir() << '\t' << hex(key->GetName()) << '\t'
                  << hex(key->GetTitle()) << '\t' << hex(stored_class.Data()) << '\t' << key->GetCycle()
                  << '\t' << key->GetVersion() << '\t' << key->GetSeekKey() << '\t' << key->GetSeekPdir()
                  << '\t' << key->GetNbytes() << '\t' << key->GetKeylen() << '\t' << key->GetObjlen()
                  << '\t' << key->GetKeep() << '\t' << key->GetDatime().Get()
                  << '\t' << hex(key->GetClassName()) << '\n';
        if (key->GetNbytes() - key->GetKeylen() != key->GetObjlen())
            throw std::runtime_error("directory fixture unexpectedly compressed");
        if (std::string(key->GetClassName()) == "TDirectoryFile") {
            auto child = dynamic_cast<TDirectoryFile *>(key->ReadObj());
            if (!child) throw std::runtime_error("directory readback failed");
            directory_inventory(*child, inventory);
        } else {
            std::unique_ptr<TObject> object(key->ReadObj());
            if (!object) throw std::runtime_error("payload readback failed");
            if (std::string(key->GetClassName()) == "TNamed") {
                if (std::string(object->GetName()) != "payload-internal-name" ||
                    std::string(object->GetTitle()) != key->GetTitle())
                    throw std::runtime_error("named-object payload properties differ");
            } else {
                auto histogram = dynamic_cast<TH1D *>(object.get());
                if (!histogram || histogram->GetBinContent(1) != 9.0)
                    throw std::runtime_error("histogram readback differs");
                histogram->SetDirectory(nullptr);
            }
        }
    }
}

void named(TDirectory &directory, const char *key_name, const char *title) {
    TNamed object("payload-internal-name", title);
    if (directory.WriteObject(&object, key_name) <= 0) throw std::runtime_error("named-object write failed");
}

void generate_directories(const std::string &path) {
    TFile file(path.c_str(), "RECREATE", "directory lookup fixture", 0);
    named(file, "same", "root first");
    named(file, "same", "root second");
    file.GetKey("same", 2)->Keep();
    named(file, "literal/slash;7", "literal raw title");
    named(file, "bytes_\xff", "non-UTF-8 name");
    TH1D histogram("unavailable", "unsupported payload", 2, 0, 2);
    histogram.SetDirectory(nullptr);
    histogram.SetBinContent(1, 9.0);
    file.WriteObject(&histogram, "unavailable");
    auto nested = file.mkdir("nested", "nested raw title");
    named(*nested, "same", "nested value");
    auto deep = nested->mkdir("deep", "deep raw title");
    named(*deep, "leaf", "deep value");
    nested->mkdir("empty", "empty raw title");
    file.GetKey("nested")->Keep();
    file.Close();
}

int main(int argc, char **argv) {
    if (std::string(gROOT->GetVersion()) != "6.40.04") throw std::runtime_error("ROOT 6.40.04 required");
    if (argc != 3) throw std::runtime_error("usage: producer generate|verify directory");
    std::string dir = argv[2];
    if (std::string(argv[1]) == "generate") {
        {
            TFile file((dir + "/keys.root").c_str(), "RECREATE", "root key fixture", 0);
            TNamed object("same", "first title");
            object.Write();
            object.SetTitle("second title");
            object.Write();
            TH1D histogram("histogram", "unsupported payload remains discoverable", 4, 0, 4);
            histogram.SetBinContent(2, 3.5);
            histogram.Write();
            TNamed long_title("long_title", std::string(300, 'x').c_str());
            long_title.Write();
            file.GetKey("same", 2)->Keep();
            file.Close();
        }
        { TFile file((dir + "/empty.root").c_str(), "RECREATE", "empty root fixture", 0); file.Close(); }
    }
    if (std::string(argv[1]) == "generate" || std::string(argv[1]) == "generate-directories")
        generate_directories(dir + "/directories.root");
    for (const auto &name : {"keys", "empty"}) {
        std::string path = dir + "/" + name + ".root";
        verify(path, std::string(name) == "empty");
        TFile file(path.c_str(), "READ");
        // TSV lets the wrapper serialize ROOT's independently observed inventory.
        std::ofstream inventory(dir + "/" + name + ".inventory.tsv");
        TIter next(file.GetListOfKeys());
        while (auto key = dynamic_cast<TKey *>(next())) {
            inventory << key->GetName() << '\t' << key->GetTitle() << '\t' << key->GetClassName()
                      << '\t' << key->GetCycle() << '\t' << key->GetVersion() << '\t' << key->GetSeekKey()
                      << '\t' << key->GetNbytes() << '\t' << key->GetKeylen() << '\t' << key->GetObjlen()
                      << '\t' << key->GetKeep() << '\n';
            if (key->GetNbytes() - key->GetKeylen() != key->GetObjlen())
                throw std::runtime_error("fixture payload unexpectedly compressed");
        }
    }
    TFile directories((dir + "/directories.root").c_str(), "READ");
    if (directories.IsZombie() || directories.TestBit(TFile::kRecovered) || directories.GetListOfKeys()->GetSize() != 6)
        throw std::runtime_error("invalid finalized directory fixture");
    std::ofstream inventory(dir + "/directories.inventory.tsv");
    directory_inventory(directories, inventory);
}
