#include <TFile.h>
#include <TH1D.h>
#include <TROOT.h>
#include <cassert>
#include <cmath>
#include <string_view>

void verify(const char *path) {
    assert(gROOT->GetVersionInt() == 64004);
    TFile file(path);
    auto *plots = file.GetDirectory("analysis/plots");
    assert(plots);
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
