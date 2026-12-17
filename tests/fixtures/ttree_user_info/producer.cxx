#include <TFile.h>
#include <TKey.h>
#include <TList.h>
#include <TNamed.h>
#include <TObjString.h>
#include <TObjArray.h>
#include <TROOT.h>
#include <TTree.h>
#include <algorithm>
#include <cassert>
#include <iomanip>
#include <iostream>
#include <memory>
#include <string>
#include <string_view>
#include <vector>

void put_branch(TTree &tree) {
    int value = 12;
    tree.Branch("x", &value, "x/I");
    tree.Fill();
    value = 25;
    tree.Fill();
    tree.Write();
}

void generate(const char *path, int compression) {
    TFile file(path, "RECREATE", "", compression);
    TTree absent("absent", "absent");
    put_branch(absent);
    TTree empty("empty", "empty");
    empty.GetUserInfo()->SetName("empty metadata");
    empty.GetUserInfo()->SetUniqueID(56);
    put_branch(empty);

    TTree events("events", "events");
    auto *list = events.GetUserInfo();
    list->SetName("ordered info");
    list->SetUniqueID(712);
    list->SetBit(BIT(17));
    auto named = std::make_unique<TNamed>("duplicate", "title\xff");
    named->SetUniqueID(101);
    named->SetBit(BIT(16));
    auto equal = std::make_unique<TNamed>("duplicate", "title\xff");
    equal->SetUniqueID(101);
    equal->SetBit(BIT(16));
    auto text = std::make_unique<TObjString>();
    TString bytes;
    bytes.Resize(5);
    bytes[0] = 'A';
    bytes[1] = '\0';
    bytes[2] = char(0x80);
    bytes[3] = char(0xff);
    bytes[4] = 'Z';
    text->String() = bytes;
    text->SetUniqueID(202);
    text->SetBit(BIT(18));
    auto unknown = std::make_unique<TObject>();
    unknown->SetUniqueID(303);

    std::string extended(260, 'o');
    extended[0] = 'L';
    extended[259] = char(0xfe);
    list->Add(named.get(), "first");
    list->Add(text.get(), "text");
    list->Add(named.get(), "alias");
    list->Add(equal.get(), extended.c_str());
    list->Add(unknown.get(), "unknown");
    list->Add(unknown.get(), "unknown-alias");
    assert(list->GetEntries() == 6);
    put_branch(events);
    list->Clear("nodelete");

    TTree nested("nested", "nested");
    auto container = std::make_unique<TObjArray>();
    container->SetName("unknown container");
    auto child = std::make_unique<TNamed>("nested target", "inside an unknown class");
    container->Add(child.get());
    nested.GetUserInfo()->Add(container.get(), "container");
    nested.GetUserInfo()->Add(child.get(), "interior");
    put_branch(nested);
    nested.GetUserInfo()->Clear("nodelete");
}

void hex(std::string_view value) {
    for (unsigned char byte : value) {
        std::cout << std::hex << std::setw(2) << std::setfill('0') << static_cast<unsigned>(byte);
    }
    std::cout << std::dec;
}

void verify(const char *path) {
    TFile file(path, "READ");
    assert(!file.IsZombie());
    constexpr unsigned status_mask = 0x00ffffff;
    for (const char *name : {"absent", "empty", "events", "nested"}) {
        const std::unique_ptr<TTree> tree(file.Get<TTree>(name));
        const auto *key = file.GetKey(name);
        assert(tree && key && tree->GetEntries() == 2);
        // Read the stored pointer without invoking the lazy GetUserInfo getter.
        const auto offset = TTree::Class()->GetDataMemberOffset("fUserInfo");
        assert(offset >= 0);
        auto *list = *reinterpret_cast<TList **>(reinterpret_cast<char *>(tree.get()) + offset);
        std::cout << "tree|" << name << '|' << key->GetSeekKey() << '|' << key->GetKeylen()
                  << '|' << key->GetNbytes() << '|' << key->GetObjlen() << '|' << (list != nullptr) << '\n';
        if (std::string_view(name) == "absent") {
            assert(list == nullptr);
            continue;
        }
        assert(list != nullptr && std::string_view(list->ClassName()) == "TList");
        std::cout << "list|" << name << '|' << list->IsA()->GetClassVersion() << '|'
                  << list->GetUniqueID() << '|' << list->TestBits(status_mask) << '|'
                  << list->GetEntries() << '|';
        hex(list->GetName());
        std::cout << '\n';
        if (std::string_view(name) == "empty") {
            assert(list->IsEmpty());
            continue;
        }
        if (std::string_view(name) == "nested") {
            assert(list->GetEntries() == 2);
            auto *container = dynamic_cast<TObjArray *>(list->At(0));
            auto *child = list->At(1);
            assert(container && child && child == container->At(0));
            std::cout << "interior|" << name << '|' << container->ClassName() << '|'
                      << child->ClassName() << '\n';
            list->Clear("nodelete");
            delete container;
            delete child;
            continue;
        }
        assert(list->GetEntries() == 6 && list->At(0) == list->At(2) && list->At(0) != list->At(3));
        assert(list->At(4) == list->At(5));
        std::vector<TObject *> unique;
        int index = 0;
        for (auto *link = list->FirstLink(); link; link = link->Next(), ++index) {
            auto *object = link->GetObject();
            const auto match = std::find(unique.begin(), unique.end(), object);
            const auto target = match - unique.begin();
            if (match == unique.end()) unique.push_back(object);
            std::cout << "link|" << name << '|' << index << '|' << target << '|'
                      << object->ClassName() << '|' << object->IsA()->GetClassVersion() << '|'
                      << object->IsA()->GetCheckSum() << '|' << object->GetUniqueID() << '|'
                      << object->TestBits(status_mask) << '|';
            hex(link->GetAddOption());
            if (auto *named = dynamic_cast<TNamed *>(object)) {
                std::cout << '|';
                hex(named->GetName());
                std::cout << '|';
                hex(named->GetTitle());
            } else if (auto *text = dynamic_cast<TObjString *>(object)) {
                assert(!dynamic_cast<TNamed *>(object));
                const auto &bytes = text->GetString();
                std::cout << '|';
                hex(std::string_view(bytes.Data(), bytes.Length()));
            }
            std::cout << '\n';
        }
        assert(index == 6 && unique.size() == 4);
        list->Clear("nodelete");
        for (auto *object : unique) delete object;
    }
}

int main(int argc, char **argv) {
    assert(gROOT->GetVersionInt() == 64004 && argc >= 3);
    if (std::string_view(argv[1]) == "generate") {
        assert(argc == 4);
        generate(argv[2], std::string_view(argv[3]) == "zlib" ? 101 : 0);
    } else {
        assert(argc == 3 && std::string_view(argv[1]) == "verify");
        verify(argv[2]);
    }
}
