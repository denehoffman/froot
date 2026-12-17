#pragma once
#include <limits>
#include <TDirectory.h>
#include <TH1.h>
#include <TH2.h>
#include <TH3.h>
#undef NDEBUG
#include <cassert>
#include <string>

template <class H>
void compare(TDirectory *original, TDirectory *copy) {
    H *a = nullptr, *b = nullptr;
    original->GetObject(H::Class_Name(), a);
    copy->GetObject(H::Class_Name(), b);
    assert(a && b && a->IsA() == H::Class() && b->IsA() == H::Class());
    assert(std::string(a->GetName()) == b->GetName());
    assert(std::string(a->GetTitle()) == b->GetTitle());
    assert(a->GetSize() == b->GetSize());
    assert(a->GetEntries() == b->GetEntries());
    assert(a->GetSumw2N() == a->GetSize() && a->GetSumw2N() == b->GetSumw2N());
    for (int i = 0; i < a->GetSize(); ++i) {
        // Compare native arrays so that integer values above 2^53 stay exact.
        assert(a->GetArray()[i] == b->GetArray()[i]);
        assert(a->GetSumw2()->At(i) == b->GetSumw2()->At(i));
        assert(a->GetBinError(i) == b->GetBinError(i));
    }
    double left[TH1::kNstat] = {}, right[TH1::kNstat] = {};
    a->GetStats(left);
    b->GetStats(right);
    for (int i = 0; i < TH1::kNstat; ++i)
        assert(left[i] == right[i]);
    auto axis = [](TAxis *x, TAxis *y) {
        assert(x->GetNbins() == y->GetNbins());
        assert(std::string(x->GetTitle()) == y->GetTitle());
        assert(x->GetXbins()->GetSize() == y->GetXbins()->GetSize());
        for (int i = 1; i <= x->GetNbins(); ++i)
            assert(std::string(x->GetBinLabel(i)) == y->GetBinLabel(i));
        for (int i = 1; i <= x->GetNbins() + 1; ++i)
            assert(x->GetBinLowEdge(i) == y->GetBinLowEdge(i));
    };
    axis(a->GetXaxis(), b->GetXaxis());
    axis(a->GetYaxis(), b->GetYaxis());
    axis(a->GetZaxis(), b->GetZaxis());
}

inline void compare_spectra(TDirectory *original, TDirectory *plots, bool has_long) {
    compare<TH1C>(original, plots);
    compare<TH1S>(original, plots);
    if (original->GetNkeys() != 12) compare<TH1I>(original, plots);
    compare<TH1F>(original, plots);
    compare<TH1D>(original, plots);
    compare<TH2C>(original, plots);
    compare<TH2S>(original, plots);
    if (original->GetNkeys() != 12) compare<TH2I>(original, plots);
    compare<TH2F>(original, plots);
    compare<TH2D>(original, plots);
    compare<TH3C>(original, plots);
    compare<TH3S>(original, plots);
    if (original->GetNkeys() != 12) compare<TH3I>(original, plots);
    compare<TH3F>(original, plots);
    compare<TH3D>(original, plots);
    if (has_long) {
#ifdef __has_include
#if __has_include(<TH1L.h>)
        compare<TH1L>(original, plots);
        compare<TH2L>(original, plots);
        compare<TH3L>(original, plots);
        return;
#endif
#endif
        assert(false && "64-bit histograms require ROOT with TH1L");
    }
}
