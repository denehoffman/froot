#include <TFile.h>
#include <TObjString.h>
#include <TNamed.h>
#include <TParameter.h>
#include <cmath>
#include <TROOT.h>
#undef NDEBUG
#include <cassert>
#include <string_view>

void verify_objects(const char *path) {
    assert(gROOT->GetVersionInt() == 64004);
    TFile file(path);
    auto *named = file.Get<TNamed>("named_copy");
    assert(named && std::string_view(named->GetName()) == "payload-internal-name");
    assert(std::string_view(named->GetTitle()) == "nested value");
    auto *description = file.Get<TNamed>("description");
    assert(description && std::string_view(description->GetTitle()) == "first run");
    auto *copied = file.Get<TParameter<Long_t>>("long_copy");
    assert(copied && copied->GetVal() == -((1LL << 45) + 9));
    assert(copied->GetUniqueID() == 305 && copied->TestBit(TParameter<Long_t>::kFirst));
    auto *flag = file.Get<TParameter<bool>>("flag");
    auto *run = file.Get<TParameter<int>>("run_id");
    auto *count = file.Get<TParameter<Long64_t>>("counter");
    auto *weight = file.Get<TParameter<float>>("weight");
    auto *scale = file.Get<TParameter<double>>("scale");
    assert(flag && flag->GetVal() && flag->IsConst());
    assert(run && run->GetVal() == -17);
    assert(count && count->GetVal() == (1LL << 54) + 3);
    assert(weight && weight->GetVal() == 0 && std::signbit(weight->GetVal()));
    assert(scale && scale->GetVal() == 1.25);
    auto *object = file.Get<TObjString>("analysis/label");
    assert(object);
    const auto &bytes = object->GetString();
    assert((std::string_view(bytes.Data(), bytes.Length()) == std::string_view("run\0alpha", 9)));
}
