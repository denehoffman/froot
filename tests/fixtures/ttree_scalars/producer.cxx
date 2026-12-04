#include <TBranch.h>
#include <TFile.h>
#include <TLeaf.h>
#include <TROOT.h>
#include <TStreamerInfo.h>
#include <TStreamerElement.h>
#include <type_traits>
#include <TTree.h>
#include <bit>
#include <cstdint>
#include <iostream>
#include <limits>
#include <stdexcept>
#include <string>

void require(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

constexpr int rows = 7;

template<class T> T value(int row) {
    if constexpr (std::is_same_v<T, bool>) {
        return row % 2 != 0;
    } else if constexpr (std::is_same_v<T, float>) {
        constexpr std::uint32_t bits[] = {
            0x00000000, 0x80000000, 0x7f800000, 0xff800000, 0x7fc12345, 0xffc54321, 0x3fa00000
        };
        return std::bit_cast<float>(bits[row]);
    } else if constexpr (std::is_same_v<T, double>) {
        constexpr std::uint64_t bits[] = {
            0x0000000000000000, 0x8000000000000000, 0x7ff0000000000000, 0xfff0000000000000,
            0x7ff8123456789abc, 0xfff8abcd12345678, 0x3ff4000000000000
        };
        return std::bit_cast<double>(bits[row]);
    } else {
        constexpr T values[] = {
            std::numeric_limits<T>::min(), std::numeric_limits<T>::max(), T(0), T(1),
            T(std::numeric_limits<T>::max() - 1), T(42), T(std::numeric_limits<T>::min() + 1)
        };
        return values[row];
    }
}

template<class T> void verify_branch(TTree &tree, const char *name, const char *type,
                                    const char *leaf_class, char code) {
    auto *branch = tree.GetBranch(name);
    auto *leaf = tree.GetLeaf(name);
    require(branch && leaf && std::string(branch->GetTitle()) == std::string(name) + "/" + code &&
            std::string(leaf->GetTypeName()) == type && std::string(leaf->IsA()->GetName()) == leaf_class &&
            leaf->GetLenStatic() == 1 && leaf->GetLenType() == sizeof(T) &&
            !leaf->GetLeafCount(), "scalar metadata differs");
    T stored{};
    require(tree.SetBranchAddress(name, &stored) == 0, "exact scalar binding failed");
    std::cout << name << ' ' << type << ' ' << leaf_class << ' ' << sizeof(T) << ' '
              << leaf->IsUnsigned() << ' ' << leaf->IsRange() << ' ' << branch->GetWriteBasket();
    for (int row = 0; row < rows; ++row) {
        require(branch->GetEntry(row) == sizeof(T), "read scalar entry");
        constexpr std::size_t bytes = sizeof(T);
        using Bits = std::conditional_t<bytes == 1, std::uint8_t,
            std::conditional_t<bytes == 2, std::uint16_t,
            std::conditional_t<bytes == 4, std::uint32_t, std::uint64_t>>>;
        auto raw = std::bit_cast<Bits>(stored);
        require(raw == std::bit_cast<Bits>(value<T>(row)), "scalar bits differ");
        std::cout << ' ' << std::hex << std::uint64_t(raw) << std::dec;
    }
    std::cout << '\n';
    for (int basket = 0; basket < branch->GetWriteBasket(); ++basket) {
        std::cout << "basket " << name << ' ' << branch->GetBasketSeek(basket) << ' '
                  << branch->GetBasketBytes()[basket] << ' ' << branch->GetBasketEntry()[basket]
                  << ' ' << branch->GetBasketEntry()[basket + 1] << '\n';
    }
    tree.ResetBranchAddress(branch);
}

struct Values {
    Bool_t boolean{};
    Char_t i8{};
    UChar_t u8{};
    Short_t i16{};
    UShort_t u16{};
    Int_t i32{};
    UInt_t u32{};
    Long64_t i64{};
    ULong64_t u64{};
    Float_t f32{};
    Double_t f64{};
};

void generate(const char *path) {
    static_assert(sizeof(Bool_t) == 1 && std::numeric_limits<Char_t>::is_signed);
    TFile file(path, "RECREATE", "", 0);
    TTree tree("events", "");
    Values v;
    tree.Branch("boolean", &v.boolean, "boolean/O", 1024);
    tree.Branch("i8", &v.i8, "i8/B", 1024);
    tree.Branch("u8", &v.u8, "u8/b", 1024);
    tree.Branch("i16", &v.i16, "i16/S", 1024);
    tree.Branch("u16", &v.u16, "u16/s", 1024);
    tree.Branch("i32", &v.i32, "i32/I", 1024);
    tree.Branch("u32", &v.u32, "u32/i", 1024);
    tree.Branch("i64", &v.i64, "i64/L", 1024);
    tree.Branch("u64", &v.u64, "u64/l", 1024);
    tree.Branch("f32", &v.f32, "f32/F", 1024);
    tree.Branch("f64", &v.f64, "f64/D", 1024);
    for (int row = 0; row < rows; ++row) {
        v = {value<Bool_t>(row), value<Char_t>(row), value<UChar_t>(row),
             value<Short_t>(row), value<UShort_t>(row), value<Int_t>(row), value<UInt_t>(row),
             value<Long64_t>(row), value<ULong64_t>(row), value<Float_t>(row), value<Double_t>(row)};
        require(tree.Fill() > 0, "fill scalar event");
        if (row % 3 == 2) tree.FlushBaskets();
    }
    require(tree.Write() > 0, "write scalar tree");
}

void verify(const char *path, const std::string &selected) {
    TFile file(path, "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetSize() == file.GetEND(),
            "scalar file did not reopen normally");
    auto *tree = file.Get<TTree>("events");
    require(tree && tree->GetEntries() == rows, "scalar event count differs");
    require(tree->GetListOfBranches()->GetEntriesFast() == (selected.empty() ? 11 : 1),
            "scalar branch count differs");
    if (selected.empty() || selected == "boolean") verify_branch<Bool_t>(*tree, "boolean", "Bool_t", "TLeafO", 'O');
    if (selected.empty() || selected == "i8") verify_branch<Char_t>(*tree, "i8", "Char_t", "TLeafB", 'B');
    if (selected.empty() || selected == "u8") verify_branch<UChar_t>(*tree, "u8", "UChar_t", "TLeafB", 'b');
    if (selected.empty() || selected == "i16") verify_branch<Short_t>(*tree, "i16", "Short_t", "TLeafS", 'S');
    if (selected.empty() || selected == "u16") verify_branch<UShort_t>(*tree, "u16", "UShort_t", "TLeafS", 's');
    if (selected.empty() || selected == "i32") verify_branch<Int_t>(*tree, "i32", "Int_t", "TLeafI", 'I');
    if (selected.empty() || selected == "u32") verify_branch<UInt_t>(*tree, "u32", "UInt_t", "TLeafI", 'i');
    if (selected.empty() || selected == "i64") verify_branch<Long64_t>(*tree, "i64", "Long64_t", "TLeafL", 'L');
    if (selected.empty() || selected == "u64") verify_branch<ULong64_t>(*tree, "u64", "ULong64_t", "TLeafL", 'l');
    if (selected.empty() || selected == "f32") verify_branch<Float_t>(*tree, "f32", "Float_t", "TLeafF", 'F');
    if (selected.empty() || selected == "f64") verify_branch<Double_t>(*tree, "f64", "Double_t", "TLeafD", 'D');
    for (auto *object : *file.GetStreamerInfoList()) {
        auto *info = static_cast<TStreamerInfo *>(object);
        const std::string name(info->GetName());
        if (name.size() != 6 || !name.starts_with("TLeaf")) continue;
        std::cout << "class " << name << ' ' << info->GetClassVersion() << ' ' << info->GetCheckSum() << '\n';
        for (auto *entry : *info->GetElements()) {
            auto *element = static_cast<TStreamerElement *>(entry);
            std::cout << "element " << element->IsA()->GetName() << ' ' << element->GetName()
                      << ' ' << element->GetType() << ' ' << element->GetSize()
                      << ' ' << element->GetTypeName() << ' ' << element->GetTitle() << '\n';
        }
    }
}

int main(int argc, char **argv) {
    require((argc == 3 || argc == 4) && std::string(gROOT->GetVersion()) == "6.40.04",
            "pinned ROOT 6.40.04 required");
    if (std::string(argv[1]) == "generate") generate(argv[2]);
    else verify(argv[2], argc == 4 ? argv[3] : "");
}
