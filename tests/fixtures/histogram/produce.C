#include <TFile.h>
#include <TH1.h>
#include <TH2.h>
#include <TH3.h>
#include <TNamed.h>
#include <TROOT.h>
#undef NDEBUG
#include <cassert>
#include <string>
#include <type_traits>

// Keep the same shapes and weights across all six storage types.
template <class H1, class H2, class H3>
void spectra(TDirectory *plots) {
    H1 line(H1::Class_Name(), "line", 3, -1., 2.);
    line.Sumw2();
    line.Fill(-2., -3.);
    line.Fill(0.5, 4.);
    line.Fill(2., 6.);
    // A conversion through double would lose the low bit.
    if constexpr (std::is_same_v<H1, TH1L>)
        line.GetArray()[4] = (1LL << 53) + 1;
    plots->WriteObject(&line, line.GetName());

    H2 plane(H2::Class_Name(), "plane;x;y;weight", 2, -1., 3., 3, 0., 6.);
    plane.Sumw2();
    plane.Fill(-2., 1., -3.);
    plane.Fill(2., 3., 4.);
    plane.Fill(0., 5., 6.);
    plots->WriteObject(&plane, plane.GetName());

    const double x[] = {-1., 0., 3.}, y[] = {0., 1., 4., 6.}, z[] = {-5., 2., 3.};
    H3 cube(H3::Class_Name(), "cube;x;y;z", 2, x, 3, y, 2, z);
    cube.Sumw2();
    cube.Fill(0.5, 6., -6., -3.);
    cube.Fill(0.5, 2., 2.5, 4.);
    cube.Fill(-0.5, 5., -1., 6.);
    plots->WriteObject(&cube, cube.GetName());
}

void produce(const char *path) {
    assert(gROOT->GetVersionInt() == 64004);
    TFile file((std::string(path) + "?reproducible=histograms.root").c_str(), "RECREATE", "", 0);
    auto *plots = file.mkdir("plots");
    const double edges[] = {-1.0, 1.0, 3.5, 10.0};
    TH1D weighted("intrinsic", "weighted spectrum", 3, edges);
    weighted.GetXaxis()->SetTitle("energy");
    weighted.GetYaxis()->SetTitle("counts");
    weighted.GetZaxis()->SetTitle("aux");
    weighted.Sumw2();
    weighted.Fill(-2.0, 1.5);
    weighted.Fill(0.0, 2.25);
    weighted.Fill(2.0, 3.0);
    weighted.Fill(4.0, 5.0);
    weighted.Fill(11.0, 7.0);
    plots->WriteObject(&weighted, "pt");

    TH1D regular("regular", "fixed bins", 4, -2.0, 2.0);
    regular.Fill(-3.0);
    regular.Fill(-1.5);
    regular.Fill(0.0);
    regular.Fill(3.0);
    plots->WriteObject(&regular, "regular");
    regular.GetListOfFunctions()->Add(new TNamed("attached", "unsupported list"));
    plots->WriteObject(&regular, "with_function");

    spectra<TH1C, TH2C, TH3C>(plots);
    spectra<TH1S, TH2S, TH3S>(plots);
    spectra<TH1I, TH2I, TH3I>(plots);
    spectra<TH1L, TH2L, TH3L>(plots);
    spectra<TH1F, TH2F, TH3F>(plots);
    spectra<TH1D, TH2D, TH3D>(plots);
}
