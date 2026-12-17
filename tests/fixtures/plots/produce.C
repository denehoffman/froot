#include <TFile.h>
#include <TGraph.h>
#include <TGraphErrors.h>
#include <TGraphAsymmErrors.h>
#include <TH3.h>
#include <TProfile.h>
#include <TProfile2D.h>
#include <TProfile3D.h>
#include <TROOT.h>
#include <TNamed.h>
#undef NDEBUG
#include <cassert>
#include <string>

void produce(const char *path) {
#ifdef __CLING__
    assert(gROOT->GetVersionInt() == 64004);
#else
    assert(gROOT->GetVersionInt() == 62404);
#endif
    TFile file((std::string(path) + "?reproducible=plots.root").c_str(), "RECREATE", "", 0);
    assert(!file.IsZombie());

    TH3I cuts("cuts", "selection;step;sample;period", 3, 0., 3., 2, 0., 2., 2, 0., 2.);
    cuts.GetXaxis()->SetBinLabel(3, "selected");
    cuts.GetXaxis()->SetBinLabel(1, "all");
    cuts.GetYaxis()->SetBinLabel(1, "signal");
    cuts.GetYaxis()->SetBinLabel(2, "background");
    cuts.GetZaxis()->SetBinLabel(2, "late");
    cuts.SetBinContent(3, 1, 2, 42);
    cuts.Write();

    const double x[] = {-1., 0., 3.}, y[] = {0., 1., 4.}, z[] = {-5., 2., 3.};
    TProfile p("response", "mean;energy;response", 2, x, -10., 10.);
    p.Fill(1., 2., 2.);
    p.Fill(1., 5., 1.);
    p.Fill(-2., -3., 4.);
    p.GetXaxis()->SetBinLabel(2, "high");
    p.Write("line");
    TProfile2D plane("plane", "spread;x;y", 2, x, 2, y, "s");
    plane.Fill(-0.5, 2., 3.);
    plane.Fill(-0.5, 2., 5.);
    plane.Fill(1., 5., -4.);
    plane.Write();
    TProfile3D cube("cube", "three;x;y;z", 2, x, 2, y, 2, z, "i");
    cube.Fill(1., 0.5, -3., 5., 2.);
    cube.Fill(1., 0.5, -3., 8., 1.);
    cube.Fill(-0.5, 3., 2., 7., 1.);
    cube.Write();

    const double a[] = {2., -1., 2.}, b[] = {4., 3., -2.};
    const double l[] = {0.5, 1., 0.}, h[] = {1., 1.5, 2.};
    TGraph graph(3, a, b);
    graph.SetNameTitle("curve", "curve");
    graph.SetLineColor(4);
    graph.SetMarkerStyle(21);
    graph.Write("points");
    TGraphErrors sym(3, a, b, l, h);
    sym.SetNameTitle("symmetric", "fit");
    sym.SetMinimum(-7.);
    sym.SetMaximum(12.);
    sym.Write();
    TGraphAsymmErrors asym(3, a, b, l, h, h, l);
    asym.SetNameTitle("asymmetric", "bands;x;y");
    asym.GetXaxis()->SetTitle("energy");
    asym.Write();
    TGraph empty;
    empty.Write("empty");
    graph.GetListOfFunctions()->Add(new TNamed("attachment", "unsupported"));
    graph.Write("attached");
}

#ifndef __CLING__
int main(int argc, char **argv) {
    assert(argc == 2);
    produce(argv[1]);
}
#endif
