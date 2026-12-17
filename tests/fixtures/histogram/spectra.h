#pragma once
#include <limits>
#include <RVersion.h>
#include <TDirectory.h>
#include <TH1.h>
#include <TH2.h>
#include <TH3.h>
#include <type_traits>

#ifdef __has_include
#if __has_include(<TH1L.h>)
#define FROOT_HAS_LONG_HISTOGRAMS
#endif
#endif

// Use identical shapes and weights in every producer release.
template <class H1, class H2, class H3>
void spectra() {
    H1 line(H1::Class_Name(), "line", 3, -1., 2.);
    line.Sumw2();
    line.Fill(-2., -3.);
    line.Fill(0.5, 4.);
    line.Fill(2., 6.);
#ifdef FROOT_HAS_LONG_HISTOGRAMS
    // A conversion through double would lose the low bit.
    if constexpr (std::is_same_v<H1, TH1L>)
        line.GetArray()[4] = (1LL << 53) + 1;
#endif
#if ROOT_VERSION_CODE < ROOT_VERSION(5,23,0)
    line.GetXaxis()->SetBinLabel(3, "high");
    line.GetXaxis()->SetBinLabel(1, "low");
#endif
    line.Write();

    H2 plane(H2::Class_Name(), "plane;x;y;weight", 2, -1., 3., 3, 0., 6.);
    plane.Sumw2();
    plane.Fill(-2., 1., -3.);
    plane.Fill(2., 3., 4.);
    plane.Fill(0., 5., 6.);
    plane.Write();

    const double x[] = {-1., 0., 3.}, y[] = {0., 1., 4., 6.}, z[] = {-5., 2., 3.};
    H3 cube(H3::Class_Name(), "cube;x;y;z", 2, x, 3, y, 2, z);
    cube.Sumw2();
    cube.Fill(0.5, 6., -6., -3.);
    cube.Fill(0.5, 2., 2.5, 4.);
    cube.Fill(-0.5, 5., -1., 6.);
    cube.Write();
}

inline void write_spectra(TDirectory *plots) {
    TDirectory *saved = gDirectory;
    plots->cd();
    spectra<TH1C, TH2C, TH3C>();
    spectra<TH1S, TH2S, TH3S>();
#if ROOT_VERSION_CODE >= ROOT_VERSION(4,0,0)
    spectra<TH1I, TH2I, TH3I>();
#endif
#ifdef FROOT_HAS_LONG_HISTOGRAMS
    spectra<TH1L, TH2L, TH3L>();
#endif
    spectra<TH1F, TH2F, TH3F>();
    spectra<TH1D, TH2D, TH3D>();
    saved->cd();
}
