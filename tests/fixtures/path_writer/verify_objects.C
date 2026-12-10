#include <TFile.h>
#include <TObjString.h>
#include <TROOT.h>
#include <cassert>
#include <string_view>

void verify_objects(const char *path) {
    assert(gROOT->GetVersionInt() == 64004);
    TFile file(path);
    auto *object = file.Get<TObjString>("analysis/label");
    assert(object);
    const auto &bytes = object->GetString();
    assert((std::string_view(bytes.Data(), bytes.Length()) == std::string_view("run\0alpha", 9)));
}
