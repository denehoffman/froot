#include <ROOT/RNTuple.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <TFile.h>
#include <TLeaf.h>
#include <TROOT.h>
#include <TTree.h>
#undef NDEBUG
#include <cassert>
#include <cstdint>

void verify_directory(const char *path) {
    assert(gROOT->GetVersionInt() == 64004);
    TFile file(path);
    auto *runs = file.GetDirectory("analysis/runs");
    auto *hits = file.GetDirectory("analysis/hits");
    assert(runs && hits && !file.GetKey("events"));
    auto *tree = runs->Get<TTree>("events");
    assert(tree && tree->GetEntries() == 1 && tree->GetEntry(0) > 0);
    assert(tree->GetLeaf("value.I"));
    auto *anchor = hits->Get<ROOT::RNTuple>("events");
    assert(anchor);
    auto reader = ROOT::RNTupleReader::Open(*anchor);
    assert(reader->GetNEntries() == 1);
    assert(reader->GetView<std::int32_t>("event")(0) == 42);
}
