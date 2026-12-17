#include "VectorRecord.h"
#include <TBranchElement.h>
#include <TFile.h>
#include <TLeaf.h>
#include <TKey.h>
#include <TStreamerInfo.h>
#include <TStreamerElement.h>
#include <TROOT.h>
#include <TTree.h>
#include <bit>
#include <cassert>
#include <cstdint>
#include <iomanip>
#include <iostream>
#include <memory>
#include <limits>
#include <string>
#include <string_view>
#include <type_traits>
#include <tuple>
#include <vector>

template<typename T>
struct Column {
    const char *name;
    std::vector<T> values;

    void fill(int row) {
        values.clear();
        const auto length = (row * 3) % 7;
        for (int i = 0; i < length; ++i) {
            const auto slot = (row + i) % 6;
            if constexpr (std::is_same_v<T, bool>) {
                values.push_back(slot % 2);
            } else if constexpr (std::is_floating_point_v<T>) {
                if constexpr (sizeof(T) == 4) {
                    const std::uint32_t bits[] = {0, 0x80000000u, 0x7f800000u, 0xff800000u, 0x7fc12345u, 0x3fa00000u};
                    values.push_back(std::bit_cast<T>(bits[slot]));
                } else {
                    const std::uint64_t bits[] = {0, 0x8000000000000000ull, 0x7ff0000000000000ull,
                        0xfff0000000000000ull, 0x7ff8123456789abcull, 0x3ff4000000000000ull};
                    values.push_back(std::bit_cast<T>(bits[slot]));
                }
            } else {
                const T cases[] = {std::numeric_limits<T>::min(), std::numeric_limits<T>::max(),
                    T(0), T(1), T(42), T(17)};
                values.push_back(cases[slot]);
            }
        }
    }
};

auto columns() {
    static_assert(std::is_signed_v<char>);
    return std::tuple{
        Column<bool>{"bool", {}}, Column<char>{"i8", {}}, Column<unsigned char>{"u8", {}},
        Column<short>{"i16", {}}, Column<unsigned short>{"u16", {}},
        Column<int>{"i32", {}}, Column<unsigned int>{"u32", {}},
        Column<Long64_t>{"i64", {}}, Column<ULong64_t>{"u64", {}},
        Column<float>{"f32", {}}, Column<double>{"f64", {}},
    };
}

void generate(const char *path) {
    TFile file(path, "RECREATE", "", 0);
    TTree tree("events", "events");
    auto fields = columns();
    std::apply([&](auto &...column) {
        auto add = [&](auto &c) {
            for (auto [suffix, split] : {std::pair{"", 0}, std::pair{"_default", 99}}) {
                const std::string name = std::string(c.name) + suffix;
                auto *branch = dynamic_cast<TBranchElement *>(tree.Branch(name.c_str(), &c.values, 1024, split));
                assert(branch);
                if (split == 0) {
                    auto *klass = TClass::GetClass(typeid(c.values));
                    std::cout << c.name << ' ' << klass->GetName() << ' ' << klass->GetClassVersion()
                              << ' ' << klass->GetCheckSum() << '\n';
                }
            }
        };
        (add(column), ...);
    }, fields);
    for (int row = 0; row < 13; ++row) {
        std::apply([&](auto &...column) { (column.fill(row), ...); }, fields);
        tree.Fill();
        if (row == 3 || row == 8) tree.FlushBaskets();
    }
    tree.Write();
    std::apply([&](auto &...column) { (file.WriteObject(&column.values, column.name), ...); }, fields);
    VectorRecord record{17, {31, -7, 88}};
    file.WriteObject(&record, "record");
}

template<typename T>
std::uint64_t bits(T value) {
    if constexpr (std::is_same_v<T, bool>) {
        return value;
    } else if constexpr (std::is_floating_point_v<T>) {
        using Unsigned = std::conditional_t<sizeof(T) == 4, std::uint32_t, std::uint64_t>;
        return std::bit_cast<Unsigned>(value);
    } else {
        return static_cast<std::make_unsigned_t<T>>(value);
    }
}

template<typename T>
void check_values(const std::vector<T> &values, const Column<T> &expected) {
    assert(values.size() == expected.values.size());
    for (std::size_t i = 0; i < values.size(); ++i) {
        assert(bits<T>(values[i]) == bits<T>(expected.values[i]));
    }
}

template<typename T>
void print_values(const std::vector<T> &values) {
    for (std::size_t i = 0; i < values.size(); ++i) {
        std::cout << std::hex << std::setw(sizeof(T) * 2) << std::setfill('0') << bits<T>(values[i]);
    }
    std::cout << std::dec;
}

template<typename T>
void check_tree(TTree *tree, Column<T> &expected, const std::string &name) {
    assert(tree && tree->GetEntries() == 13);
    auto *branch = dynamic_cast<TBranchElement *>(tree->GetBranch(name.c_str()));
    auto *klass = TClass::GetClass(typeid(expected.values));
    assert(branch && branch->GetEntries() == 13 && branch->GetListOfBranches()->GetEntries() == 0);
    assert(branch->GetClassName() == std::string_view(klass->GetName()));
    assert(branch->GetClassVersion() == klass->GetClassVersion());
    assert(branch->GetType() == 0 && branch->GetID() == -1 && branch->GetStreamerType() == -1);
    auto *leaf = static_cast<TLeaf *>(branch->GetListOfLeaves()->At(0));
    assert(branch->GetListOfLeaves()->GetEntries() == 1 && leaf->GetBranch() == branch);
    assert(std::string_view(leaf->GetName()) == name && leaf->GetLeafCount() == nullptr);
    std::cout << "branch|" << name << '|' << branch->GetClassName() << '|'
              << branch->GetClassVersion() << '|' << klass->GetCheckSum() << '|'
              << branch->GetSplitLevel() << '|' << leaf->ClassName() << '|'
              << leaf->GetLenStatic() << '|' << leaf->GetLenType() << '|'
              << sizeof(T) << '\n';
    const auto *starts = branch->GetBasketEntry();
    const auto *sizes = branch->GetBasketBytes();
    for (int i = 0; i < branch->GetWriteBasket(); ++i) {
        std::cout << "basket|" << name << '|' << branch->GetBasketSeek(i) << '|' << sizes[i]
                  << '|' << starts[i] << '|' << starts[i + 1] << '\n';
    }
    std::vector<T> values;
    auto *address = &values;
    assert(tree->SetBranchAddress(name.c_str(), &address) == 0);
    for (int i = 0; i < 13; ++i) {
        assert(branch->GetEntry(i) > 0);
        expected.fill(i);
        check_values(values, expected);
        std::cout << "row|" << name << '|' << i << '|' << values.size() << '|';
        print_values(values);
        std::cout << '\n';
    }
    tree->ResetBranchAddresses();
}

template<typename T>
void check_object(TFile &file, Column<T> &expected) {
    auto *key = file.GetKey(expected.name);
    assert(key);
    const auto *klass = TClass::GetClass(typeid(expected.values));
    assert(std::string_view(key->GetClassName()) == klass->GetName());
    std::vector<T> *read = nullptr;
    file.GetObject(expected.name, read);
    const std::unique_ptr<std::vector<T>> values(read);
    assert(values);
    expected.fill(12);
    check_values(*values, expected);
    std::cout << "object|" << expected.name << '|' << key->GetClassName() << '|' << key->GetSeekKey()
              << '|' << key->GetKeylen() << '|' << key->GetNbytes() << '|' << values->size() << '|';
    print_values(*values);
    std::cout << '\n';
}

void check_record(TFile &file) {
    const std::unique_ptr<VectorRecord> record(file.Get<VectorRecord>("record"));
    assert(record && record->tag == 17 && (record->items == std::vector<int>{31, -7, 88}));
    const std::unique_ptr<TList> infos(file.GetStreamerInfoList());
    auto *info = static_cast<TStreamerInfo *>(infos->FindObject("VectorRecord"));
    assert(info != nullptr);
    auto *element = static_cast<TStreamerSTL *>(info->GetElements()->At(1));
    assert(element->GetSTLtype() == 1 && element->GetCtype() == 3);
    std::cout << "record|VectorRecord|" << info->GetClassVersion() << '|' << info->GetCheckSum()
              << '|' << element->GetSize() << '|' << element->GetType() << '|' << element->GetTypeName() << '\n';
}

void verify(const char *path, std::string_view mode, std::string_view selection) {
    TFile file(path, "READ");
    assert(!file.IsZombie());
    auto fields = columns();
    std::apply([&](auto &...column) {
        auto read = [&](auto &c) {
            if (selection != "*" && selection != c.name) return;
            if (mode == "all" || mode == "tree") check_tree(file.Get<TTree>("events"), c, c.name);
            if (mode == "all") check_tree(file.Get<TTree>("events"), c, std::string(c.name) + "_default");
            if (mode == "all" || mode == "object") check_object(file, c);
        };
        (read(column), ...);
    }, fields);
    if (mode == "all" || mode == "record") check_record(file);
    if (mode == "all" || mode == "tree") {
        const std::unique_ptr<TList> infos(file.GetStreamerInfoList());
        for (const auto *name : {"TBranchElement", "TLeafElement"}) {
            auto *info = static_cast<TStreamerInfo *>(infos->FindObject(name));
            assert(info != nullptr);
            std::cout << "metadata|" << name << '|' << info->GetClassVersion() << '|' << info->GetCheckSum() << '\n';
        }
    }
}

int main(int argc, char **argv) {
    assert(argc >= 3 && gROOT->GetVersionInt() == 64004);
    if (std::string_view(argv[1]) == "generate") {
        assert(argc == 3);
        generate(argv[2]);
    } else {
        assert(std::string_view(argv[1]) == "verify" && argc == 5);
        verify(argv[2], argv[3], argv[4]);
    }
}
