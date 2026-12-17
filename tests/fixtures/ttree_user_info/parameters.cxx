#include <TFile.h>
#include <TKey.h>
#include <TList.h>
#include <TNamed.h>
#include <TObjArray.h>
#include <TObjString.h>
#include <TParameter.h>
#include <TROOT.h>
#include <TStreamerElement.h>
#include <TStreamerInfo.h>
#include <TLorentzVector.h>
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
#include <vector>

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

TList *storedUserInfo(TTree &tree)
{
    const auto offset = TTree::Class()->GetDataMemberOffset("fUserInfo");
    assert(offset >= 0);
    return *reinterpret_cast<TList **>(reinterpret_cast<char *>(&tree) + offset);
}

void verifyWritten(const char *path, const char *physicsPath)
{
    TFile file(path, "READ");
    assert(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
    const std::unique_ptr<TTree> events(file.Get<TTree>("events"));
    const std::unique_ptr<TTree> empty(file.Get<TTree>("empty"));
    const std::unique_ptr<TTree> absent(file.Get<TTree>("absent"));
    assert(events && events->GetEntries() == 4);
    assert(empty && empty->GetEntries() == 3);
    assert(absent && absent->GetEntries() == 3 && storedUserInfo(*absent) == nullptr);
    auto *emptyList = storedUserInfo(*empty);
    assert(emptyList && emptyList->IsEmpty() && std::string_view(emptyList->GetName()) == "present empty");
    int event = 0;
    assert(events->SetBranchAddress("value", &event) == 0);
    for (int i = 0; i < 4; ++i) {
        assert(events->GetEntry(i) > 0 && event == (i == 3 ? 11 : 3 + 2 * i));
    }

    auto *list = storedUserInfo(*events);
    assert(list && list->GetEntries() == 11 && list->At(0) == list->At(10));
    assert(std::string_view(list->GetName()) == "ordered info");
    assert(list->GetUniqueID() == 712 && list->TestBits(flags) == BIT(17));
    check<bool>(list->At(0), "dupe", true, 301, BIT(17));
    check<float>(list->At(1), "float", floatBits, 302, BIT(18));
    check<double>(list->At(2), "double", doubleBits, 303, BIT(16));
    check<int>(list->At(3), "integer", -101, 304, 0);
    check<Long_t>(list->At(4), "long\xfe", longValue, 305, BIT(19));
    check<Long64_t>(list->At(5), "int64", long64Value, 306, BIT(20));
    assert(list->At(6) != list->At(7));
    for (int i : {6, 7}) {
        const auto *named = dynamic_cast<const TNamed *>(list->At(i));
        assert(named && std::string_view(named->GetName()) == "dupe");
        assert(std::string_view(named->GetTitle()) == "title\xff");
    }
    const auto *text = dynamic_cast<const TObjString *>(list->At(8));
    assert(text && std::string_view(text->GetString().Data(), text->GetString().Length())
        == std::string_view("A\0\x80\xffZ", 5));
    const auto *vector = dynamic_cast<const TLorentzVector *>(list->At(9));
    TFile physics(physicsPath, "READ");
    const std::unique_ptr<TLorentzVector> expected(physics.Get<TLorentzVector>("p4"));
    assert(vector && expected);
    assert(vector->E() == expected->E() && vector->X() == expected->X()
        && vector->Y() == expected->Y() && vector->Z() == expected->Z());
    assert(vector->GetUniqueID() == expected->GetUniqueID());
    assert(vector->TestBits(flags) == expected->TestBits(flags));
    const auto momentumOffset = TLorentzVector::Class()->GetDataMemberOffset("fP");
    assert(momentumOffset >= 0);
    const auto &momentum = *reinterpret_cast<const TVector3 *>(
        reinterpret_cast<const char *>(vector) + momentumOffset);
    const auto &expectedMomentum = *reinterpret_cast<const TVector3 *>(
        reinterpret_cast<const char *>(expected.get()) + momentumOffset);
    assert(momentum.GetUniqueID() == expectedMomentum.GetUniqueID());
    assert(momentum.TestBits(flags) == expectedMomentum.TestBits(flags));

    std::string extended(260, 'o');
    extended[0] = 'L';
    extended.back() = char(0xfe);
    const std::string_view options[] = {
        "parameter", "parameter", "parameter", "parameter", "parameter", "parameter",
        "named", extended, "text", "record", "alias",
    };
    auto *link = list->FirstLink();
    for (const auto option : options) {
        assert(link && std::string_view(link->GetAddOption()) == option);
        link = link->Next();
    }
    assert(!link);
    list->RemoveLast();
}

void verifySingleWriter(const char *path, bool counted)
{
    TFile file(path, "READ");
    assert(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
    const std::unique_ptr<TTree> tree(file.Get<TTree>(counted ? "counted" : "events"));
    assert(tree && tree->GetEntries() == (counted ? 11 : 4));
    auto *list = storedUserInfo(*tree);
    assert(list && std::string_view(list->GetName()) == (counted ? "counted metadata" : "accepted metadata"));
    int value = 0;
    if (counted) {
        int count = 0;
        int data[1] = {};
        assert(tree->SetBranchAddress("n", &count) == 0);
        assert(tree->SetBranchAddress("data", data) == 0);
        for (int i = 0; i < 11; ++i) {
            assert(tree->GetEntry(i) > 0 && count == 1 && data[0] == 12);
        }
        assert(list->GetEntries() == 2 && list->At(0) == list->At(1));
        const auto *text = dynamic_cast<const TObjString *>(list->At(0));
        assert(text && std::string_view(text->GetName()) == "attached");
        assert(std::string_view(list->FirstLink()->GetAddOption()) == "one");
        assert(std::string_view(list->LastLink()->GetAddOption()) == "two");
    } else {
        assert(tree->SetBranchAddress("value", &value) == 0);
        for (int i = 0; i < 4; ++i) {
            assert(tree->GetEntry(i) > 0 && value == (i == 3 ? 11 : 3 + 2 * i));
        }
        assert(list->GetEntries() == 3 && list->At(0) == list->At(2) && list->At(0) != list->At(1));
        for (int i : {0, 1}) {
            const auto *named = dynamic_cast<const TNamed *>(list->At(i));
            assert(named && std::string_view(named->GetName()) == "source");
            assert(std::string_view(named->GetTitle()) == "title\xff");
        }
        assert(std::string_view(list->FirstLink()->GetAddOption()) == "first");
        assert(std::string_view(list->FirstLink()->Next()->GetAddOption()) == "equal");
        assert(std::string_view(list->LastLink()->GetAddOption()) == "alias");
    }
    list->RemoveLast();
}

void verifyCopiedKeys(const char *path)
{
    TFile file(path, "READ");
    assert(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
    auto *directory = file.GetDirectory("output");
    assert(directory && directory->GetListOfKeys()->GetSize() == 2);
    const auto *latest = directory->GetKey("same");
    const auto *earlier = directory->GetKey("same", 1);
    assert(latest && latest->GetCycle() == 2 && latest->GetKeep() == 1);
    assert(std::string_view(latest->GetClassName()) == "TNamed");
    assert(std::string_view(latest->GetTitle()) == "root second");
    assert(earlier && std::string_view(earlier->GetTitle()) == "nested value");
    const auto *renamed = file.GetKey("renamed", 2);
    assert(renamed && renamed->GetKeep() == 1 && std::string_view(renamed->GetTitle()) == "rewritten\xff");
    const std::unique_ptr<TNamed> named(file.Get<TNamed>("renamed;2"));
    assert(named && std::string_view(named->GetName()) == "payload-internal-name");
    assert(std::string_view(named->GetTitle()) == "root second");
    const auto *converted = file.GetKey("converted", 7);
    assert(converted && std::string_view(converted->GetClassName()) == "TVector3");
    const std::unique_ptr<TVector3> momentum(file.Get<TVector3>("converted;7"));
    assert(momentum && momentum->X() == 1.25 && momentum->Y() == -2.5 && momentum->Z() == 3.75);
    const std::unique_ptr<std::vector<int>> values(file.Get<std::vector<int>>("i32"));
    assert(values && values->size() == 1 && values->front() == INT32_MIN);
}

void verifyCopiedLists(const char *path)
{
    TFile file(path, "READ");
    assert(!file.IsZombie() && !file.TestBit(TFile::kRecovered));
    const std::unique_ptr<TTree> copied(file.Get<TTree>("copied"));
    assert(copied && copied->GetEntries() == 1);
    auto *list = storedUserInfo(*copied);
    assert(list && list->GetEntries() == 9 && list->At(0) == list->At(8));
    check<bool>(list->At(0), "dupe", true, 301, BIT(17));
    check<float>(list->At(1), "float", floatBits, 302, BIT(18));
    check<double>(list->At(2), "double", doubleBits, 303, BIT(16));
    check<int>(list->At(3), "integer", -101, 304, 0);
    check<Long_t>(list->At(4), "long\xfe", longValue, 305, BIT(19));
    check<Long64_t>(list->At(5), "int64", long64Value, 306, BIT(20));
    const auto *named = dynamic_cast<const TNamed *>(list->At(6));
    const auto *text = dynamic_cast<const TObjString *>(list->At(7));
    assert(named && std::string_view(named->GetTitle()) == "distinct target");
    assert(text && std::string_view(text->GetName()) == "text");
    const std::string_view options[] = {
        "parameter", "parameter", "parameter", "parameter", "parameter", "parameter", "named", "string", "alias",
    };
    auto *link = list->FirstLink();
    for (auto option : options) {
        assert(link && std::string_view(link->GetAddOption()) == option);
        link = link->Next();
    }
    assert(!link);
    list->RemoveLast();

    const std::unique_ptr<TTree> selected(file.Get<TTree>("selected"));
    assert(selected);
    auto *selection = storedUserInfo(*selected);
    assert(selection && selection->GetEntries() == 3 && selection->At(0) == selection->At(1));
    assert(std::string_view(selection->FirstLink()->GetAddOption()) == "alias");
    assert(std::string_view(selection->FirstLink()->Next()->GetAddOption()) == "parameter");
    check<double>(selection->At(2), "double", doubleBits, 303, BIT(16));
    selection->Remove(selection->At(0));

    const std::unique_ptr<TTree> subset(file.Get<TTree>("subset"));
    assert(subset);
    auto *items = storedUserInfo(*subset);
    assert(items && items->GetEntries() == 4 && items->GetUniqueID() == 712 && items->TestBits(flags) == BIT(17));
    assert(std::string_view(items->GetName()) == "ordered info");
    assert(items->At(0) == items->At(2) && items->At(0) != items->At(3));
    const auto *raw = dynamic_cast<const TObjString *>(items->At(1));
    assert(raw && std::string_view(raw->GetString().Data(), raw->GetString().Length())
        == std::string_view("A\0\x80\xffZ", 5));
    std::string extended(260, 'o');
    extended[0] = 'L';
    extended.back() = char(0xfe);
    assert(std::string_view(items->LastLink()->GetAddOption()) == extended);
    items->Remove(items->At(0));
    const std::unique_ptr<TTree> empty(file.Get<TTree>("empty"));
    const std::unique_ptr<TTree> absent(file.Get<TTree>("absent"));
    assert(empty && storedUserInfo(*empty) && storedUserInfo(*empty)->IsEmpty());
    assert(absent && !storedUserInfo(*absent));
}

int main(int argc, char **argv)
{
    assert(argc >= 3 && gROOT->GetVersionInt() == 64004);
    if (std::string_view(argv[1]) == "verify-written") {
        assert(argc == 4);
        verifyWritten(argv[2], argv[3]);
        return 0;
    }
    assert(argc == 3);
    const std::string_view mode(argv[1]);
    if (mode == "generate") generate(argv[2]);
    else if (mode == "verify") verify(argv[2]);
    else if (mode == "verify-counted") verifySingleWriter(argv[2], true);
    else if (mode == "verify-single") verifySingleWriter(argv[2], false);
    else if (mode == "verify-copied-keys") verifyCopiedKeys(argv[2]);
    else if (mode == "verify-copied-lists") verifyCopiedLists(argv[2]);
    else assert(false);
}
