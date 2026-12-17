#include <TBranchElement.h>
#include <TFile.h>
#include <TKey.h>
#include <TLeaf.h>
#include <TROOT.h>
#include <TStreamerInfo.h>
#include <TString.h>
#include <TTree.h>
#include <array>
#include <cassert>
#include <cstring>
#include <iomanip>
#include <iostream>
#include <memory>
#include <string>
#include <string_view>

std::string value(int row) {
    switch (row) {
        case 0: return {};
        case 1: return "plain";
        case 2: return std::string("\x80\xff\xc3\x28", 4);
        case 3: return std::string("A\0\0Z", 4);
        default: {
            const int lengths[] = {254, 255, 256, 300};
            std::string result;
            for (int i = 0; i < lengths[row - 4]; ++i) result.push_back(char(1 + i % 255));
            return result;
        }
    }
}

void assign(TString &dest, const std::string &bytes) {
    dest.Resize(bytes.size());
    for (std::size_t i = 0; i < bytes.size(); ++i) dest[i] = bytes[i];
}

void hex(std::string_view bytes) {
    for (unsigned char byte : bytes) std::cout << std::hex << std::setw(2)
        << std::setfill('0') << static_cast<unsigned>(byte);
    std::cout << std::dec;
}

void generate(const char *path) {
    TFile file(path, "RECREATE", "", 0);
    TTree tree("events", "events");
    std::string std_value;
    TString root_value;
    char leaf_value[512] = {};
    auto *std_branch = tree.Branch("std", &std_value, 4096, 0);
    auto *root_branch = tree.Branch("root", &root_value, 4096, 99);
    auto *leaf = tree.Branch("leaf", leaf_value, "leaf/C", 4096);
    assert(std_branch && root_branch && leaf);
    for (int row = 0; row < 8; ++row) {
        std_value = value(row);
        assign(root_value, std_value);
        std::memcpy(leaf_value, std_value.data(), std_value.size());
        leaf_value[std_value.size()] = 0;
        tree.Fill();
        if (row == 3 || row == 5) tree.FlushBaskets();
    }
    tree.Write();
    std_value = value(3);
    assign(root_value, std_value);
    file.WriteObject(&std_value, "stdValue");
    file.WriteObject(&root_value, "rootValue");
}

void verify_branch(TTree &tree, TBranch &branch) {
    const std::string_view name = branch.GetName();
    assert(branch.GetEntries() == 8 && tree.GetEntries() == 8);
    assert(branch.GetListOfLeaves()->GetEntries() == 1 && branch.GetListOfBranches()->GetEntries() == 0);
    auto *leaf = static_cast<TLeaf *>(branch.GetListOfLeaves()->At(0));
    assert(leaf->GetBranch() == &branch && leaf->GetName() == name);
    std::cout << "branch|" << name << '|' << branch.ClassName() << '|' << branch.GetTitle()
              << '|' << branch.GetSplitLevel() << '|' << leaf->ClassName() << '|'
              << leaf->GetLenStatic() << '|' << leaf->GetLenType() << '|' << leaf->GetMaximum() << '\n';
    if (auto *element = dynamic_cast<TBranchElement *>(&branch)) {
        auto *klass = TClass::GetClass(element->GetClassName());
        assert(klass && element->GetID() == -1 && element->GetType() == -1 && element->GetStreamerType() == -1);
        std::cout << "element|" << name << '|' << element->GetClassName() << '|'
                  << element->GetClassVersion() << '|' << klass->GetCheckSum() << '\n';
    } else {
        assert(name == "leaf" && std::string_view(leaf->ClassName()) == "TLeafC");
    }
    for (int i = 0; i < branch.GetWriteBasket(); ++i) {
        std::cout << "basket|" << name << '|' << branch.GetBasketSeek(i) << '|'
                  << branch.GetBasketBytes()[i] << '|' << branch.GetBasketEntry()[i]
                  << '|' << branch.GetBasketEntry()[i + 1] << '\n';
    }

    std::array<char, 512> text = {};
    std::string std_value;
    auto *std_address = &std_value;
    TString root_value;
    auto *root_address = &root_value;
    const auto *branch_name = branch.GetName();
    if (name == "leaf") {
        assert(tree.SetBranchAddress(branch_name, text.data()) >= 0);
    } else if (name == "std") {
        assert(tree.SetBranchAddress(branch_name, &std_address) >= 0);
    } else {
        assert(name == "root" && tree.SetBranchAddress(branch_name, &root_address) >= 0);
    }
    for (int row = 0; row < 8; ++row) {
        assert(branch.GetEntry(row) >= 0);
        auto expected = value(row);
        std::string_view observed;
        if (name == "leaf") {
            expected.resize(std::strlen(expected.c_str()));
            observed = text.data();
        } else if (name == "std") {
            observed = std_value;
        } else {
            observed = std::string_view(root_value.Data(), root_value.Length());
        }
        assert(observed == expected);
        std::cout << "entry|" << name << '|' << row << '|';
        hex(observed);
        std::cout << '\n';
    }
    tree.ResetBranchAddresses();
}

void verify(const char *path) {
    TFile file(path, "READ");
    assert(!file.IsZombie());
    if (auto *tree = file.Get<TTree>("events")) {
        for (auto *object : *tree->GetListOfBranches()) {
            verify_branch(*tree, *static_cast<TBranch *>(object));
        }
    }
    for (const auto *name : {"stdValue", "rootValue"}) {
        auto *key = file.GetKey(name);
        if (!key) continue;
        const std::string expected = value(3);
        const std::string_view klass = key->GetClassName();
        if (klass == "string") {
            const std::unique_ptr<std::string> read(file.Get<std::string>(name));
            assert(read && *read == expected);
        } else {
            const std::unique_ptr<TString> read(file.Get<TString>(name));
            assert(klass == "TString" && read && std::string_view(read->Data(), read->Length()) == expected);
        }
        std::cout << "key|" << name << '|' << key->GetClassName() << '|' << key->GetSeekKey()
                  << '|' << key->GetKeylen() << '|' << key->GetNbytes() << '|';
        hex(expected);
        std::cout << '\n';
    }
    std::unique_ptr<TList> info(file.GetStreamerInfoList());
    for (auto *object : *info) {
        std::string_view name = object->GetName();
        if (name == "TLeafC" || name == "TString" || name == "string"
            || name == "TBranchElement" || name == "TLeafElement") {
            auto *klass = static_cast<TStreamerInfo *>(object);
            std::cout << "info|" << name << '|' << klass->GetClassVersion() << '|'
                      << klass->GetCheckSum() << '\n';
        }
    }
}

int main(int argc, char **argv) {
    assert(argc == 3 && gROOT->GetVersionInt() == 64004);
    if (std::string_view(argv[1]) == "generate") {
        generate(argv[2]);
    } else {
        assert(std::string_view(argv[1]) == "verify");
        verify(argv[2]);
    }
}
