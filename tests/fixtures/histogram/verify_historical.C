#include "compare.h"
#include <TError.h>
#include <TFile.h>
#include <TROOT.h>

static void compare_file(const char *fixture, const char *path) {
    // Open the copy before ROOT has registered any source dictionaries.
    TFile output(path);
    assert(!output.IsZombie() && !output.TestBit(TFile::kRecovered));
    TFile input(fixture);
    assert(!input.IsZombie() && !input.TestBit(TFile::kRecovered));
#ifndef __CLING__
    assert(input.GetVersion() == gROOT->GetVersionInt());
#endif
    auto *original = input.GetDirectory("plots");
    auto *plots = output.GetDirectory("plots");
    assert(original && plots && original->GetNkeys() == plots->GetNkeys());
    assert(original->GetNkeys() == 12 || original->GetNkeys() == 15 || original->GetNkeys() == 18);
    compare_spectra(original, plots, original->GetNkeys() == 18);
}

#ifdef __CLING__
void verify_historical(const char *directory) {
    assert(gROOT->GetVersionInt() == 64004);
    for (const char *name : {"spectra305.root", "spectra404.root", "spectra404-cs.root", "spectra510.root",
                             "spectra522.root", "spectra534.root", "spectra608.root", "spectra612.root",
                             "spectra616.root", "spectra624.root", "spectra624-zlib.root",
                             "spectra632.root"}) {
        const std::string fixture = std::string("tests/fixtures/histogram/") + name;
        const std::string copy = std::string(directory) + "/" + name;
        compare_file(fixture.c_str(), copy.c_str());
    }
}
#else
// Compile with a historical release to check its own fixture and copy.
int main(int argc, char **argv) {
    assert(argc == 3);
    // Old ROOT can report list cleanup failures after all values matched.
    gErrorAbortLevel = kError;
    compare_file(argv[1], argv[2]);
}
#endif
