#include "compare.h"
#include <TFile.h>
#include <TROOT.h>
#include <string_view>

void verify(const char *path, const char *fixture = "tests/fixtures/histogram/histograms.root") {
    assert(gROOT->GetVersionInt() == 64004);
    TFile file(path);
    auto *plots = file.GetDirectory("analysis/plots");
    assert(plots);
    assert(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
    TFile input(fixture);
    auto *original = input.GetDirectory("plots");
    assert(original);
    compare_spectra(original, plots, true);

    auto *matrix = plots->Get<TH2F>("matrix");
    assert(matrix && matrix->GetSumw2N() == 16);
    assert(matrix->GetBinContent(2, 1) == -2.25);
    assert(matrix->GetBinContent(1, 2) == 3.);
    assert(matrix->GetBinContent(0, 1) == 0.);
    assert(std::string_view(matrix->GetYaxis()->GetTitle()) == "angle");
    auto *volume = plots->Get<TH3I>("volume");
    assert(volume && volume->GetNcells() == 60);
    assert(std::string_view(volume->GetZaxis()->GetTitle()) == "layer");
    for (int z = 1; z <= 3; ++z)
        for (int x = 1; x <= 2; ++x)
            assert(volume->GetBinContent(x, 1, z) == 2 * (z - 1) + x);

    auto *pt = plots->Get<TH1D>("pt");
    assert(pt && pt->GetNbinsX() == 3 && pt->GetEntries() == 5);
    assert(std::string_view(pt->GetName()) == "intrinsic");
    assert(std::string_view(pt->GetTitle()) == "weighted spectrum");
    assert(std::string_view(pt->GetXaxis()->GetTitle()) == "energy");
    assert(std::string_view(pt->GetYaxis()->GetTitle()) == "counts");
    assert(std::string_view(pt->GetZaxis()->GetTitle()) == "aux");
    assert(pt->GetXaxis()->GetXbins()->GetSize() == 4);
    const double edges[] = {-1., 1., 3.5, 10.};
    for (int i = 0; i < 4; ++i)
        assert(pt->GetXaxis()->GetBinLowEdge(i + 1) == edges[i]);
    const double content[] = {1.5, 2.25, 3., 5., 7.};
    for (int i = 0; i < 5; ++i) {
        assert(pt->GetBinContent(i) == content[i]);
        assert(pt->GetBinError(i) == content[i]);
    }

    auto *regular = plots->Get<TH1D>("regular");
    assert(regular && regular->GetNbinsX() == 4 && regular->GetSumw2N() == 0);
    assert(regular->GetXaxis()->GetXbins()->GetSize() == 0);
    assert(regular->GetBinContent(0) == 1. && regular->GetBinContent(5) == 1.);

    auto *fresh = plots->Get<TH1D>("constructed_key");
    assert(fresh && fresh->GetNbinsX() == 4 && fresh->GetSumw2N() == 6);
    assert(std::string_view(fresh->GetName()) == "constructed");
    assert(std::string_view(fresh->GetTitle()) == "constructed spectrum");
    assert(std::string_view(fresh->GetXaxis()->GetTitle()) == "mass");
    assert(fresh->GetXaxis()->GetXmin() == -2. && fresh->GetXaxis()->GetXmax() == 2.);
    assert(fresh->GetXaxis()->GetXbins()->GetSize() == 0);
    for (int i = 0; i < 6; ++i) {
        assert(fresh->GetBinContent(i) == (i + 1) * (i + 1));
        assert(fresh->GetBinError(i) == i + 1);
    }
}
