#include <TClonesArray.h>
#include <TFile.h>
#include <TH1D.h>
#include <TList.h>
#include <TLorentzVector.h>
#include <TMap.h>
#include <TObjString.h>
#include <TTree.h>
#include <TVector3.h>
#undef NDEBUG
#include <cassert>
#include <cmath>
#include <string>

// Run from the repository root after exporting the path writer test files.
void verify_historical(const char *directory) {
    for (const auto *version : {"534", "608", "612", "624"}) {
        const bool mixed = std::string(version) != "624";
        for (bool copy : {false, true}) {
            auto path = (copy ? std::string(directory) + "/historical-"
                              : std::string("tests/fixtures/ttree_legacy/native")) + version + ".root";
            TFile file(path.c_str());
            auto *tree = file.Get<TTree>("events");
            assert(tree && tree->GetEntries() == (copy ? 4 : 7));
            if (mixed) {
                auto *map = dynamic_cast<TMap *>(tree->GetUserInfo()->FindObject("NameToPIDMap"));
                assert(map && std::string(map->GetValue("beam")->GetName()) == "22");
            }
            ULong64_t id;
            UInt_t count;
            Int_t pid[3];
            Double_t weight;
            TLorentzVector *beam = nullptr;
            TVector3 *vertex = nullptr;
            TClonesArray *tracks = nullptr;
            assert(tree->SetBranchAddress("EventNumber", &id) == 0);
            assert(tree->SetBranchAddress("NumBeam", &count) == 0);
            assert(tree->SetBranchAddress("Beam__PID", pid) == 0);
            assert(tree->SetBranchAddress("Weight", &weight) == 0);
            if (mixed) {
                assert(tree->SetBranchAddress("Beam", &beam) == 0);
                assert(tree->SetBranchAddress("Vertex", &vertex) == 0);
                assert(tree->SetBranchAddress("Tracks", &tracks) == 0);
            }
            for (int i = 0; i < tree->GetEntries(); ++i) {
                const int row = copy ? 2*i : i;
                assert(tree->GetEntry(i) > 0);
                assert(id == (1ULL << 63) + row && count == row % 4 && weight == row - 2.5);
                for (unsigned j = 0; j < count; ++j)
                    assert(pid[j] == 10*row + j);
                if (!mixed) continue;
                assert(beam && beam->X() == row && beam->E() == row + 8.);
                assert(vertex && std::signbit(vertex->X()) && vertex->Z() == row - 2.);
                assert(tracks && tracks->GetEntriesFast() == count);
                for (unsigned j = 0; j < count; ++j) {
                    auto *p4 = dynamic_cast<TLorentzVector *>(tracks->At(j));
                    assert(p4 && p4->E() == 10. + 2*row + j);
                }
            }
            tree->ResetBranchAddresses();
            delete tracks;
            delete vertex;
            delete beam;
            auto *h = file.Get<TH1D>("polarization");
            assert(h && h->GetEntries() == 5 && h->GetNbinsX() == 3);
            const double edges[] = {-2., 0., 3., 7.};
            const double bins[] = {.5, 1., 2., 3., 4.};
            for (int i = 0; i < 4; ++i)
                assert(h->GetXaxis()->GetBinLowEdge(1+i) == edges[i]);
            for (int i = 0; i < 5; ++i) {
                assert(h->GetBinContent(i) == bins[i]);
                assert(h->GetBinError(i) == bins[i]);
            }
        }
    }
}
