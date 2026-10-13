// ROOT is an independent development oracle, never a runtime dependency.
#include <TFile.h>
#include <TKey.h>
#include <TNamed.h>
#include <TH1D.h>
#include <TROOT.h>
#include <TIterator.h>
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
}
