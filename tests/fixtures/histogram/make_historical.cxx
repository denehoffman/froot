#include "spectra.h"
#include <TFile.h>
#include <TROOT.h>
#include <cstdlib>
#undef NDEBUG
#include <cassert>

// Compile against the release under test. Require its exact version so a
// different ROOT installation cannot silently replace the intended producer.
int main(int argc, char **argv) {
    assert((argc == 3 || argc == 4) && gROOT->GetVersionInt() == std::atoi(argv[1]));
    const int compression = argc == 4 ? std::atoi(argv[3]) : 0;
    TFile output(argv[2], "RECREATE", "", compression);
    assert(!output.IsZombie());
    auto *plots = output.mkdir("plots");
    assert(plots);
    write_spectra(plots);
#ifdef FROOT_HAS_LONG_HISTOGRAMS
    assert(plots->GetNkeys() == 18);
#elif ROOT_VERSION_CODE < ROOT_VERSION(4,0,0)
    assert(plots->GetNkeys() == 12);
#else
    assert(plots->GetNkeys() == 15);
#endif
    output.Close();
}
