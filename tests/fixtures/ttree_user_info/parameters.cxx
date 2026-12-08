#include <TFile.h>
#include <TList.h>
#include <TNamed.h>
#include <TObjArray.h>
#include <TObjString.h>
#include <TParameter.h>
#include <TROOT.h>
#include <TStreamerElement.h>
#include <TStreamerInfo.h>
#include <TTree.h>

#include <bit>
#include <cassert>
#include <cstdint>
#include <iomanip>
#include <iostream>
#include <memory>
#include <string>
#include <string_view>
#include <type_traits>

constexpr auto floatBits = 0x80000000u;
constexpr auto doubleBits = 0x7ff8000000004b17ull;
constexpr auto longValue = -((1L << 45) + 9);
constexpr auto long64Value = (1LL << 54) + 19;
constexpr auto flags = 0x00ffffffu;

void writeTree(TTree &tree)
{
    int value = 42;
    tree.Branch("value", &value, "value/I");
    tree.Fill();
    tree.Write();
}

void generate(const char *path)
{
    TFile file((std::string(path) + "?reproducible=parameters.root").c_str(), "RECREATE", "", 0);
    assert(!file.IsZombie());
    TParameter<Bool_t> boolean("dupe", true, 'M');
    TParameter<Float_t> single("float", std::bit_cast<float>(floatBits), 'm');
    TParameter<Double_t> precise("double", std::bit_cast<double>(doubleBits), '*');
    TParameter<Int_t> integer("integer", -101, '+');
    TParameter<Long_t> wide("long\xfe", longValue, 'f');
    TParameter<Long64_t> fixed("int64", long64Value, 'l');
    TObject *values[] = {&boolean, &single, &precise, &integer, &wide, &fixed};
    for (unsigned i = 0; i < 6; ++i) values[i]->SetUniqueID(301 + i);

    TTree numeric("numeric", "");
    auto *list = numeric.GetUserInfo();
    for (auto *value : values) list->Add(value, "parameter");
    TNamed named("dupe", "distinct target");
    TObjString text("text");
    list->Add(&named, "named");
    list->Add(&text, "string");
    list->Add(&boolean, "alias");
    writeTree(numeric);
    list->Clear("nodelete");

    TTree mixed("mixed", "");
    TObjArray unknown;
    unknown.SetName("unavailable");
    auto *possiblyNamed = mixed.GetUserInfo();
    possiblyNamed->Add(&unknown, "unknown name");
    possiblyNamed->Add(&integer, "one known match");
    writeTree(mixed);
    possiblyNamed->Clear("nodelete");
    file.WriteObject(&wide, "parameter-key");
}

void hex(std::string_view value)
{
    for (unsigned char byte : value) std::cout << std::hex << std::setw(2) << std::setfill('0') << unsigned(byte);
    std::cout << std::dec;
}

template<class T, class V>
void check(TObject *object, const char *name, V value, unsigned id, unsigned status)
{
    const auto *parameter = dynamic_cast<const TParameter<T> *>(object);
    assert(parameter && std::string_view(parameter->GetName()) == name && parameter->GetUniqueID() == id);
    const auto bits = parameter->TestBits(flags);
    assert(bits == (status | TParameter<T>::kIsConst));
    V actual;
    if constexpr (std::is_floating_point_v<T>) actual = std::bit_cast<V>(parameter->GetVal());
    else actual = parameter->GetVal();
    assert(actual == value);
    const auto *source = parameter->IsA();
    const auto *info = source->GetStreamerInfo();
    const auto *element = dynamic_cast<const TStreamerElement *>(info->GetElements()->At(2));
    assert(element && std::string_view(element->GetName()) == "fVal");
    std::cout << "parameter|" << source->GetName() << '|' << info->GetClassVersion() << '|'
              << info->GetCheckSum() << '|' << element->GetTypeName() << '|' << element->GetType() << '|'
              << element->GetSize() << '|' << id << '|' << bits << '|' << actual << '|';
    hex(parameter->GetName());
    std::cout << '\n';
}

void verify(const char *path)
{
    TFile file(path, "READ");
    assert(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
    const std::unique_ptr<TTree> numeric(file.Get<TTree>("numeric"));
    assert(numeric && numeric->GetEntries() == 1);
    auto *values = numeric->GetUserInfo();
    assert(values->GetEntries() == 9 && values->At(0) == values->At(8));
    check<bool>(values->At(0), "dupe", true, 301, BIT(17));
    check<float>(values->At(1), "float", floatBits, 302, BIT(18));
    check<double>(values->At(2), "double", doubleBits, 303, BIT(16));
    check<int>(values->At(3), "integer", -101, 304, 0);
    check<Long_t>(values->At(4), "long\xfe", longValue, 305, BIT(19));
    check<Long64_t>(values->At(5), "int64", long64Value, 306, BIT(20));
    assert(dynamic_cast<TNamed *>(values->At(6)) && std::string_view(values->At(6)->GetName()) == "dupe");
    assert(dynamic_cast<TObjString *>(values->At(7)) && std::string_view(values->At(7)->GetName()) == "text");
    values->RemoveLast();
    const std::unique_ptr<TTree> mixed(file.Get<TTree>("mixed"));
    auto *links = mixed->GetUserInfo();
    assert(links->GetEntries() == 2 && std::string_view(links->At(1)->GetName()) == "integer");
    auto *array = dynamic_cast<TObjArray *>(links->At(0));
    assert(array && std::string_view(array->GetName()) == "unavailable");
    std::cout << "unavailable|" << array->ClassName() << '|' << array->IsA()->GetClassVersion() << '\n';
    auto *key = file.Get<TParameter<Long_t>>("parameter-key");
    assert(key && key->GetVal() == longValue && std::string_view(key->GetName()) == "long\xfe");
    delete key;
}

int main(int argc, char **argv)
{
    assert(argc == 3 && gROOT->GetVersionInt() == 64004);
    if (std::string_view(argv[1]) == "generate") generate(argv[2]);
    else {
        assert(std::string_view(argv[1]) == "verify");
        verify(argv[2]);
    }
}
