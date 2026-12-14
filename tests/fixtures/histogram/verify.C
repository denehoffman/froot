#include <TFile.h>
#include <TH1.h>
#include <TH2.h>
#include <TH3.h>
#include <TROOT.h>
#undef NDEBUG
#include <cassert>
#include <cmath>
#include <string_view>

template <class H>
void compare(TDirectory *original, TDirectory *copy) {
    auto *a = original->Get<H>(H::Class_Name());
    auto *b = copy->Get<H>(H::Class_Name());
    assert(a && b && a->IsA() == b->IsA());
    assert(a->GetNcells() == b->GetNcells());
    assert(a->GetEntries() == b->GetEntries());
    assert(a->GetSumw2N() == b->GetSumw2N());
    for (int i = 0; i < a->GetNcells(); ++i) {
        // Compare native arrays so that integer values above 2^53 stay exact.
        assert(a->GetArray()[i] == b->GetArray()[i]);
        assert(a->GetBinError(i) == b->GetBinError(i));
    }
    double left[TH1::kNstat] = {}, right[TH1::kNstat] = {};
    a->GetStats(left);
    b->GetStats(right);
    for (int i = 0; i < TH1::kNstat; ++i)
        assert(left[i] == right[i]);
    auto axis = [](TAxis *x, TAxis *y) {
        assert(x->GetNbins() == y->GetNbins());
        assert(std::string_view(x->GetTitle()) == y->GetTitle());
        assert(x->GetXbins()->GetSize() == y->GetXbins()->GetSize());
        for (int i = 1; i <= x->GetNbins() + 1; ++i)
            assert(x->GetBinLowEdge(i) == y->GetBinLowEdge(i));
    };
    axis(a->GetXaxis(), b->GetXaxis());
    axis(a->GetYaxis(), b->GetYaxis());
    axis(a->GetZaxis(), b->GetZaxis());
}

void verify(const char *path, const char *fixture = "tests/fixtures/histogram/histograms.root") {
    assert(gROOT->GetVersionInt() == 64004);
    TFile file(path);
    auto *plots = file.GetDirectory("analysis/plots");
    assert(plots);
    assert(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
    TFile input(fixture);
    auto *original = input.GetDirectory("plots");
    assert(original);
    compare<TH1C>(original, plots);
    compare<TH1S>(original, plots);
    compare<TH1I>(original, plots);
    compare<TH1L>(original, plots);
    compare<TH1F>(original, plots);
    compare<TH1D>(original, plots);
    compare<TH2C>(original, plots);
    compare<TH2S>(original, plots);
    compare<TH2I>(original, plots);
    compare<TH2L>(original, plots);
    compare<TH2F>(original, plots);
    compare<TH2D>(original, plots);
    compare<TH3C>(original, plots);
    compare<TH3S>(original, plots);
    compare<TH3I>(original, plots);
    compare<TH3L>(original, plots);
    compare<TH3F>(original, plots);
    compare<TH3D>(original, plots);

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
