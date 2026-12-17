#include <TBranch.h>
#include <TFile.h>
#include <TKey.h>
#include <TLeaf.h>
#include <TTree.h>

#include <algorithm>
#include <array>
#include <bit>
#include <cstdint>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>
#include <string_view>

namespace {
void require(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

void check_file(TFile &file) {
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "generated file did not reopen normally");
}

TTree &tree(TFile &file, const char *name, int entries, bool compressed) {
    auto *key = file.GetKey(name);
    require(key != nullptr, "missing TTree key");
    const auto stored = key->GetNbytes() - key->GetKeylen();
    if (compressed) {
        require(stored < key->GetObjlen(), "expected compressed TTree metadata");
        std::array<char, 3> magic{};
        require(!file.ReadBuffer(magic.data(), key->GetSeekKey() + key->GetKeylen(), magic.size()),
                "read compressed TTree metadata header");
        require(magic == std::array<char, 3>{'Z', 'L', 8}, "expected ROOT zlib header");
    } else {
        require(stored == key->GetObjlen(), "expected raw TTree metadata");
    }
    auto *result = file.Get<TTree>(name);
    require(result && result->GetEntries() == entries, "unexpected TTree entry count");
    return *result;
}

TLeaf &leaf(TTree &tree, const char *name, std::string_view type, int size) {
    auto *result = tree.GetLeaf(name);
    if (!result || result->GetTypeName() != type || result->GetLenStatic() != size) {
        throw std::runtime_error(std::string("unexpected leaf type or extent for ") + name +
                                 (result ? ": " + std::string(result->GetTypeName()) + " " +
                                               std::to_string(result->GetLenStatic()) : ": missing"));
    }
    return *result;
}

std::string bytes(std::string_view hex) {
    if (hex == "-") return {};
    require(hex.size() % 2 == 0, "expected paired hex digits");
    std::string result;
    for (std::size_t index = 0; index < hex.size(); index += 2) {
        result.push_back(static_cast<char>(std::stoul(std::string(hex.substr(index, 2)), nullptr, 16)));
    }
    return result;
}

void verify(const char *profiles_path, const char *counted_path, const char *expected_path, bool compressed) {
    // These destinations outlive every tree binding. They are sized for the
    // largest admitted array and text in the bounded generator.
    struct Packet {
        int bins[2];
        int stamp;
    } packet{};
    int id{}, count{};
    std::array<char, 32> text{};
    float pairs[5][2]{};
    TFile profiles(profiles_path, "READ"), counted(counted_path, "READ");
    check_file(profiles);
    check_file(counted);
    std::ifstream expected(expected_path);
    int entries;
    require(bool(expected >> entries) && entries >= 0 && entries <= 34, "invalid expected entry count");
    auto &ids = tree(profiles, "ids", entries, compressed);
    auto &arrays = tree(profiles, "bins", entries, compressed);
    auto &labels = tree(profiles, "labels", entries, compressed);
    auto &events = tree(counted, "events", entries, compressed);
    leaf(ids, "id", "Int_t", 1);
    leaf(arrays, "bin", "Int_t", 2);
    leaf(arrays, "stamp", "Int_t", 1);
    auto *text_leaf = labels.GetLeaf("text");
    require(text_leaf && std::string_view(text_leaf->ClassName()) == "TLeafC" &&
                text_leaf->GetLenStatic() > 0 && text_leaf->GetLenStatic() <= int(text.size()),
            "expected a bounded C string leaf");
    auto &pairs_leaf = leaf(events, "pairs", "Float_t", 2);
    auto &count_leaf = leaf(events, "n", "Int_t", 1);
    require(pairs_leaf.GetLeafCount() == &count_leaf, "expected pairs to use the n leaf counter");
    auto *pairs_branch = pairs_leaf.GetBranch();
    auto *count_branch = count_leaf.GetBranch();
    require(pairs_branch && count_branch && pairs_branch != count_branch, "expected separate count and pairs branches");
    require(ids.SetBranchAddress("id", &id) >= 0, "bind id");
    require(arrays.SetBranchAddress("packet", static_cast<void *>(&packet)) >= 0, "bind fixed leaf list");
    require(labels.SetBranchAddress("text", text.data()) >= 0, "bind text");
    require(events.SetBranchAddress("n", &count) >= 0, "bind counter");
    require(events.SetBranchAddress("pairs", &pairs[0][0]) >= 0, "bind counted pairs");

    for (int entry = 0; entry < entries; ++entry) {
        int expected_id, first_bin, second_bin, expected_count;
        std::string expected_text;
        require(bool(expected >> expected_id >> first_bin >> second_bin >> expected_text >> expected_count),
                "read expected event");
        require(expected_count >= 0 && expected_count <= 5, "expected counter exceeds fixture bounds");
        text.fill('\x7f');
        const auto id_bytes = ids.GetEntry(entry);
        const auto array_bytes = arrays.GetEntry(entry);
        const auto label_bytes = labels.GetEntry(entry);
        require(count_branch->GetEntry(entry) > 0 && count == expected_count, "read and verify bounded pair count");
        const auto pair_bytes = pairs_branch->GetEntry(entry);
        if (id_bytes <= 0 || array_bytes <= 0 || label_bytes < 0 ||
            (label_bytes == 0 && expected_text != "-") || pair_bytes < 0 ||
            (pair_bytes == 0 && count != 0)) {
            throw std::runtime_error("ROOT entry " + std::to_string(entry) + " returned " +
                                     std::to_string(id_bytes) + ", " + std::to_string(array_bytes) + ", " +
                                     std::to_string(label_bytes) + ", " + std::to_string(pair_bytes) + " bytes");
        }
        require(id == expected_id && packet.stamp == expected_id && packet.bins[0] == first_bin &&
                    packet.bins[1] == second_bin,
                "scalar or record mismatch");
        const auto end = std::find(text.begin(), text.end(), '\0');
        require(end != text.end() && std::string_view(text.data(), end - text.begin()) == bytes(expected_text),
                "text bytes mismatch");
        for (int row = 0; row < expected_count; ++row) {
            for (float value : pairs[row]) {
                std::uint32_t bits;
                require(bool(expected >> std::hex >> bits >> std::dec), "read expected floating point bits");
                require(std::bit_cast<std::uint32_t>(value) == bits, "counted pair value mismatch");
            }
        }
    }
    std::string extra;
    require(!(expected >> extra) && expected.eof(), "unexpected trailing expected data");
    for (auto *tree : {&ids, &arrays, &labels, &events}) tree->ResetBranchAddresses();
}
} // namespace

int main(int argc, char **argv) {
    try {
        require(argc == 5, "usage: verify profiles.root counted.root expected.txt raw|zlib");
        const std::string_view transport(argv[4]);
        require(transport == "raw" || transport == "zlib", "unknown transport");
        verify(argv[1], argv[2], argv[3], transport == "zlib");
    } catch (const std::exception &error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
