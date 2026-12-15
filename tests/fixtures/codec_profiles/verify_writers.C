// Reopen fresh froot output with the pinned C++ ROOT release.
#include <ROOT/RNTupleReader.hxx>
#include <TBranch.h>
#include <TError.h>
#include <TFile.h>
#include <TH1.h>
#include <TKey.h>
#include <TROOT.h>
#include <TTree.h>
#undef NDEBUG
#include <cassert>
#include <cstdint>
#include <string>

void verify_writers(const char *directory) {
    assert(gROOT->GetVersionInt() == 64004);
    gErrorAbortLevel = kError;
    constexpr int rows = 48000;
    for (int code : {104, 401, 505, 207}) {
        const auto path = std::string(directory) + "/codec-" + std::to_string(code) + ".root";
        TFile file(path.c_str(), "READ");
        assert(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
        assert(file.GetCompressionSettings() == code);
        for (const auto *name : {"events", "cuts"}) {
            auto *key = file.GetKey(name);
            assert(key && key->GetNbytes() - key->GetKeylen() < key->GetObjlen());
        }
        auto *hist = file.Get<TH1I>("cuts");
        assert(hist && hist->GetBinContent(3) == 42);
        assert(std::string(hist->GetXaxis()->GetBinLabel(3)) == "accepted");

        auto *tree = file.Get<TTree>("events");
        assert(tree && tree->GetEntries() == rows);
        auto *branch = tree->GetBranch("x");
        assert(branch && branch->GetCompressionSettings() == code);
        assert(branch->GetZipBytes() < branch->GetTotBytes());
        std::int32_t x = 0;
        assert(tree->SetBranchAddress("x", &x) >= 0);

        auto ntuple = ROOT::RNTupleReader::Open("modern", path);
        auto field = ntuple->GetView<std::int32_t>("x");
        assert(ntuple->GetNEntries() == rows);
        for (int i = 0; i < rows; ++i) {
            assert(tree->GetEntry(i) > 0);
            assert(x == i % 13 - 6 && field(i) == x);
        }
        const auto &desc = ntuple->GetDescriptor();
        assert(desc.GetNClusters() == 1 && desc.GetNPhysicalColumns() == 1);
        for (const auto &cluster : desc.GetClusterIterable()) {
            assert(cluster.GetColumnRange(0).GetCompressionSettings() == static_cast<unsigned>(code));
            const auto &pages = cluster.GetPageRange(0).GetPageInfos();
            assert(pages.size() == 1 && pages[0].HasChecksum());
            assert(pages[0].GetLocator().GetNBytesOnStorage() < rows * sizeof(x));
        }
    }
}
