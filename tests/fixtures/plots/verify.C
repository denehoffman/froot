#include <TFile.h>
#include <TGraph.h>
#include <TGraphAsymmErrors.h>
#include <TGraphErrors.h>
#include <TH3.h>
#include <TProfile.h>
#include <TProfile2D.h>
#include <TProfile3D.h>
#include <TROOT.h>
#undef NDEBUG
#include <cassert>
#include <string>
#include <TError.h>

static void compare_axis(TAxis *a, TAxis *b, bool copy) {
    assert(a->GetNbins() == b->GetNbins());
    assert(a->IsAlphanumeric() == b->IsAlphanumeric());
    assert(a->CanExtend() == b->CanExtend());
    assert(a->GetXbins()->GetSize() == b->GetXbins()->GetSize());
    if (copy) assert(std::string(a->GetTitle()) == b->GetTitle());
    for (int i = 1; i <= a->GetNbins(); ++i) {
        assert(a->GetBinLowEdge(i) == b->GetBinLowEdge(i));
        assert(a->GetBinUpEdge(i) == b->GetBinUpEdge(i));
        assert(std::string(a->GetBinLabel(i)) == b->GetBinLabel(i));
    }
}

template <class P>
static void profile(TDirectory *source, TDirectory *target, const char *name, bool copy) {
    auto *a = source->Get<P>(name);
    auto *b = target->Get<P>(name);
    assert(a && b && a->IsA() == b->IsA());
    assert(a->GetNcells() == b->GetNcells() && a->GetEntries() == b->GetEntries());
    assert(std::string(a->GetErrorOption()) == b->GetErrorOption());
    assert(a->GetSumw2N() == b->GetSumw2N());
    assert(a->GetBinSumw2()->GetSize() == b->GetBinSumw2()->GetSize());
    for (int i = 0; i < a->GetNcells(); ++i) {
        assert(a->GetArray()[i] == b->GetArray()[i]);
        assert(a->GetSumw2()->At(i) == b->GetSumw2()->At(i));
        if (a->GetBinSumw2()->GetSize())
            assert(a->GetBinSumw2()->At(i) == b->GetBinSumw2()->At(i));
        assert(a->GetBinEntries(i) == b->GetBinEntries(i));
        assert(a->GetBinEffectiveEntries(i) == b->GetBinEffectiveEntries(i));
        assert(a->GetBinContent(i) == b->GetBinContent(i));
        assert(a->GetBinError(i) == b->GetBinError(i));
    }
    double left[TH1::kNstat] = {}, right[TH1::kNstat] = {};
    a->GetStats(left);
    b->GetStats(right);
    for (int i = 0; i < TH1::kNstat; ++i)
        assert(left[i] == right[i]);
    if (copy) {
        assert(std::string(a->GetName()) == b->GetName());
        assert(std::string(a->GetTitle()) == b->GetTitle());
    }
    compare_axis(a->GetXaxis(), b->GetXaxis(), copy);
    compare_axis(a->GetYaxis(), b->GetYaxis(), copy);
    compare_axis(a->GetZaxis(), b->GetZaxis(), copy);
}

static void graph(TDirectory *source, TDirectory *target, const char *name, bool copy) {
    auto *a = source->Get<TGraph>(name);
    auto *b = target->Get<TGraph>(name);
    assert(a && b && a->IsA() == b->IsA() && a->GetN() == b->GetN());
    for (int i = 0; i < a->GetN(); ++i) {
        assert(a->GetPointX(i) == b->GetPointX(i) && a->GetPointY(i) == b->GetPointY(i));
        assert(a->GetErrorXlow(i) == b->GetErrorXlow(i));
        assert(a->GetErrorXhigh(i) == b->GetErrorXhigh(i));
        assert(a->GetErrorYlow(i) == b->GetErrorYlow(i));
        assert(a->GetErrorYhigh(i) == b->GetErrorYhigh(i));
    }
    if (copy) {
        assert(std::string(a->GetName()) == b->GetName());
        assert(std::string(a->GetTitle()) == b->GetTitle());
        assert(a->GetLineColor() == b->GetLineColor());
        assert(a->GetMarkerStyle() == b->GetMarkerStyle());
        assert(a->GetMinimum() == b->GetMinimum() && a->GetMaximum() == b->GetMaximum());
    }
}

static void compare_file(const char *source_path, const char *path) {
    TFile output(path);
    assert(!output.IsZombie() && !output.TestBit(TFile::kRecovered));
    TFile source(source_path);
    assert(!source.IsZombie());
    auto *plots = output.GetDirectory("plots");
    assert(plots);
    auto *cuts = plots->Get<TH3I>("cuts");
    assert(cuts && cuts->GetBinContent(3, 1, 2) == 42);
    auto *original = source.Get<TH3I>("cuts");
    compare_axis(original->GetXaxis(), cuts->GetXaxis(), true);
    compare_axis(original->GetYaxis(), cuts->GetYaxis(), true);
    compare_axis(original->GetZaxis(), cuts->GetZaxis(), true);
    auto *fresh = output.Get<TH1D>("cutflow");
    assert(fresh && fresh->GetXaxis()->IsAlphanumeric() && fresh->GetXaxis()->CanExtend());
    assert(fresh->GetXaxis()->FindBin("accepted") == 3);
    assert(fresh->GetBinContent(3) == 3.);
    for (bool copy : {true, false}) {
        TDirectory *target = copy ? plots : &output;
        profile<TProfile>(&source, target, "line", copy);
        profile<TProfile2D>(&source, target, "plane", copy);
        profile<TProfile3D>(&source, target, "cube", copy);
        for (auto *key : {"points", "symmetric", "asymmetric"})
            graph(&source, target, key, copy);
    }
    graph(&source, plots, "empty", true);
    assert(plots->Get<TProfile>("line")->GetYmin() == -10.);
    assert(plots->Get<TProfile>("line")->GetYmax() == 10.);
    auto *bands = plots->Get<TGraphAsymmErrors>("asymmetric");
    assert(std::string(bands->GetXaxis()->GetTitle()) == "energy");
}

#ifdef __CLING__
void verify(const char *directory) {
    assert(gROOT->GetVersionInt() == 64004);
    for (const char *name : {"plots624.root", "plots.root"}) {
        auto source = std::string("tests/fixtures/plots/") + name;
        auto path = std::string(directory) + "/" + name;
        compare_file(source.c_str(), path.c_str());
    }
}
#else
int main(int argc, char **argv) {
    assert(argc == 2 && gROOT->GetVersionInt() == 62404);
    gErrorAbortLevel = kError;
    compare_file("tests/fixtures/plots/plots624.root", argv[1]);
}
#endif
