#include <ROOT/RNTupleReader.hxx>
#include <TROOT.h>
#include <array>
#include <bit>
#undef NDEBUG
#include <cassert>
#include <cstdint>
#include <optional>
#include <string>
#include <utility>
#include <variant>
#include <vector>

void verify_rntuple_skim(const char *directory) {
    assert(gROOT->GetVersionInt() == 64004);
    const std::string prefix = std::string(directory) + "/";
    {
        auto reader = ROOT::RNTupleReader::Open("events", prefix + "rntuple-skim.root");
        auto event = reader->GetView<std::int32_t>("event");
        auto hits = reader->GetView<std::vector<std::int32_t>>("hits");
        auto pair = reader->GetView<std::array<float, 2>>("pair");
        assert(reader->GetNEntries() == 2 && event(0) == 99 && event(1) == 42);
        assert(hits(0).empty() && hits(1) == (std::vector<std::int32_t>{1, 2, 3}));
        assert((pair(0) == std::array<float, 2>{2.5f, -2.5f}));
        assert((pair(1) == std::array<float, 2>{1.5f, -1.5f}));
    }
    {
        using Record = std::pair<std::int32_t, std::uint64_t>;
        using Nested = std::vector<std::vector<Record>>;
        using Flat = std::vector<std::array<std::int32_t, 2>>;
        auto reader = ROOT::RNTupleReader::Open("events", prefix + "nested-skim.root");
        auto pair = reader->GetView<Record>("pair");
        auto nested = reader->GetView<Nested>("nested");
        auto flat = reader->GetView<Flat>("flat");
        constexpr std::uint64_t entries[] = {2, 6, 12, 13};
        assert(reader->GetNEntries() == std::size(entries));
        for (std::size_t row = 0; row < std::size(entries); ++row) {
            const auto entry = entries[row];
            assert(pair(row) == Record(int(entry * 100) - 700, (1ULL << 63) + entry * 100));
            const auto &groups = nested(row);
            assert(groups.size() == ((entry >= 5 && entry < 10) ? 0 : entry % 4));
            for (std::size_t j = 0; j < groups.size(); ++j) {
                assert(groups[j].size() == (entry + 2 * j) % 5);
                for (std::size_t k = 0; k < groups[j].size(); ++k) {
                    const auto number = entry * 100 + j * 10 + k;
                    assert(groups[j][k] == Record(int(number) - 700, (1ULL << 63) + number));
                }
            }
            const auto &arrays = flat(row);
            assert(arrays.size() == entry % 3);
            for (std::size_t j = 0; j < arrays.size(); ++j) {
                assert(arrays[j][0] == int(entry * 10 + j));
                assert(arrays[j][1] == -1 - int(entry * 10 + j));
            }
        }
    }
    {
        auto reader = ROOT::RNTupleReader::Open("events", prefix + "choices-skim.root");
        auto maybe = reader->GetView<std::optional<std::int32_t>>("maybe");
        auto choice = reader->GetView<std::variant<std::int32_t, double>>("choice");
        constexpr int entries[] = {1, 2, 6, 8, 13};
        assert(reader->GetNEntries() == std::size(entries));
        for (std::size_t row = 0; row < std::size(entries); ++row) {
            const int entry = entries[row];
            if (entry % 3 == 0 || (entry >= 5 && entry < 10))
                assert(!maybe(row));
            else
                assert(maybe(row) == entry * 5 - 43);
            if (entry % 2 == 0)
                assert(std::get<0>(choice(row)) == entry * 9 - 100);
            else
                assert(std::bit_cast<std::uint64_t>(std::get<1>(choice(row))) ==
                       (entry == 1 ? 1ULL << 63 : 0x7ff8000000000040ULL + entry));
        }
        auto empty = ROOT::RNTupleReader::Open("events", prefix + "rntuple-empty.root");
        empty->GetView<std::optional<std::int32_t>>("maybe");
        empty->GetView<std::variant<std::int32_t, double>>("choice");
        assert(empty->GetNEntries() == 0);
    }
    {
        auto reader = ROOT::RNTupleReader::Open("events", prefix + "strings-skim.root");
        auto value = reader->GetView<std::string>("value");
        assert(reader->GetNEntries() == 2);
        assert(value(0) == std::string("x\0y", 3));
        assert(value(1) == std::string("\xff\0\x80z", 4));
    }
}
