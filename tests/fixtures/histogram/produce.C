#include "spectra.h"
#include <TFile.h>
#include <TNamed.h>
#include <TROOT.h>
#undef NDEBUG
#include <cassert>
#include <string>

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

    write_spectra(plots);
}
