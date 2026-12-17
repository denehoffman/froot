#include "../../tests/fixtures/conventional_records/Records.h"
#include "../../tests/fixtures/custom_streamers/ExternalRecord.h"

#include <ROOT/RDataFrame.hxx>
#include <TBranch.h>
#include <TBranchElement.h>
#include <TClonesArray.h>
#include <TFile.h>
#include <TKey.h>
#include <TLeaf.h>
#include <TNamed.h>
#include <TObjString.h>
#include <TStreamerInfo.h>
#include <TTree.h>
#include <TLorentzVector.h>

#include <algorithm>
#include <array>
#include <bit>
#include <chrono>
#include <cstdint>
#include <fcntl.h>
#include <fstream>
#include <iostream>
#include <map>
#include <memory>
#include <optional>
#include <stdexcept>
#include <string>
#include <string_view>
#include <tuple>
#include <unistd.h>
#include <vector>

using Clock = std::chrono::steady_clock;
using U64 = std::uint64_t;

void require(bool value, const char *message) {
    if (!value) throw std::runtime_error(message);
}

struct Result {
    U64 rows = 0, words = 0, bytes = 0, digest = 0;
    bool operator==(const Result &) const = default;

    void merge(const Result &other) {
        rows += other.rows;
        words += other.words;
        bytes += other.bytes;
        digest += other.digest;
    }
};

struct Row {
    U64 hash, words = 0, bytes = 0;
    bool owned;
    std::vector<std::pair<U64, U64>> materialized;

    Row(U64 index, bool materialize) : hash(index + 1), owned(materialize) {}
    void consume(U64 word, U64 width) {
        ++words;
        bytes += width;
        hash = (hash * 1000003) ^ (word + width);
    }
    void push(U64 word, U64 width) {
        if (owned) materialized.emplace_back(word, width);
        else consume(word, width);
    }
    void i32(int value) { push(static_cast<std::uint32_t>(value), 4); }
    void f64(double value) { push(std::bit_cast<U64>(value), 8); }
    void string(std::string_view value) {
        push(value.size(), 0);
        for (unsigned char byte : value) push(byte, 1);
    }
    void finish(Result &result) {
        for (auto [word, width] : materialized) consume(word, width);
        result.merge({1, words, bytes, hash});
    }
};

std::unique_ptr<TFile> open(const char *path) {
    std::unique_ptr<TFile> file(TFile::Open(path, "READ"));
    require(file && !file->IsZombie() && !file->TestBit(TFile::kRecovered) && file->GetEND() == file->GetSize(),
            "file failed ordinary finalized readback");
    return file;
}

TTree &tree(TFile &file, const char *name) {
    auto *value = file.Get<TTree>(name);
    require(value != nullptr, "missing TTree");
    value->SetCacheSize(0);
    return *value;
}

void lorentz(Row &row, const TLorentzVector &value, bool narrow) {
    row.f64(value.E());
    if (!narrow) {
        row.f64(value.Px());
        row.f64(value.Py());
        row.f64(value.Pz());
    }
}

void metadata(Row &row, TTree &tree) {
    auto *info = tree.GetUserInfo();
    row.push(info->GetSize(), 0);
    row.string(info->GetName());
    for (auto *obj : *info) {
        auto *named = dynamic_cast<TNamed *>(obj);
        require(named != nullptr, "expected named metadata");
        row.string(named->GetName());
        row.string(named->GetTitle());
    }
}

TDirectory &run_directory(TFile &file) {
    auto *dir = file.GetDirectory("run");
    require(dir != nullptr, "missing run directory");
    return *dir;
}

template <class Consume>
U64 catalog(TFile &file, Consume consume) {
    auto &directory = run_directory(file);
    std::vector<TKey *> keys;
    for (auto *value : *directory.GetListOfKeys()) keys.push_back(static_cast<TKey *>(value));
    std::sort(keys.begin(), keys.end(), [](TKey *left, TKey *right) {
        return std::tuple(std::string_view(left->GetName()), left->GetCycle()) <
               std::tuple(std::string_view(right->GetName()), right->GetCycle());
    });
    U64 index = 0;
    for (auto *key : keys) {
        require(std::string_view(key->GetClassName()) == "TObjString", "unexpected catalog class");
        std::unique_ptr<TObject> raw(key->ReadObj());
        auto *value = dynamic_cast<TObjString *>(raw.get());
        require(value != nullptr, "load catalog object");
        consume(index++, *key, *value);
    }
    return index;
}

Result catalog_read(TFile &file, int passes) {
    Result result;
    U64 offset = 0;
    for (int pass = 0; pass < passes; ++pass) {
        offset += catalog(file, [&](U64 index, TKey &key, TObjString &object) {
            Row row(offset + index, false);
            row.string(key.GetName());
            row.i32(key.GetCycle());
            const auto &text = object.GetString();
            row.string(std::string_view(text.Data(), text.Length()));
            row.finish(result);
        });
    }
    return result;
}

template <class T, class Consume>
void objects(Result &result, TTree &tree, const char *branch, int passes, bool owned, Consume consume,
             bool fresh_context = false) {
    T *value = nullptr;
    tree.SetBranchStatus("*", false);
    tree.SetBranchStatus((std::string(branch) + "*").c_str(), true);
    require(tree.SetBranchAddress(branch, &value) >= 0, "bind object branch");
    if (fresh_context) tree.GetBranch(branch)->SetAutoDelete(true);
    for (int pass = 0; pass < passes; ++pass) {
        for (Long64_t entry = 0; entry < tree.GetEntries(); ++entry) {
            require(tree.GetEntry(entry) > 0 && value, "read object event");
            Row row(pass * tree.GetEntries() + entry, owned);
            consume(row, *value);
            row.finish(result);
        }
    }
    tree.ResetBranchAddresses();
    delete value;
}

constexpr int LIMIT = 8;
struct Jagged {
    int n{};
    int ids[LIMIT]{}, flags[LIMIT]{};
};

struct Arrays {
    Jagged &value;
    TBranch *counter, *ids = nullptr, *flags = nullptr;

    Arrays(TTree &tree, Jagged &data, bool need_ids, bool need_flags)
        : value(data), counter(tree.GetBranch("n")) {
        require(counter && tree.SetBranchAddress("n", &value.n) >= 0, "bind jagged counter");
        if (need_ids) {
            ids = tree.GetBranch("ids");
            require(ids && tree.SetBranchAddress("ids", value.ids) >= 0, "bind jagged ids");
        }
        if (need_flags) {
            flags = tree.GetBranch("flags");
            require(flags && tree.SetBranchAddress("flags", value.flags) >= 0, "bind jagged flags");
        }
    }

    void load(Long64_t entry) const {
        require(counter->GetEntry(entry) > 0 && value.n >= 0 && value.n < LIMIT, "read bounded counter");
        for (auto *branch : {ids, flags}) {
            if (branch) {
                const auto bytes = branch->GetEntry(entry);
                require(bytes > 0 || (value.n == 0 && bytes == 0), "read jagged values");
            }
        }
    }

    void consume(Row &row) const {
        row.i32(value.n);
        if (ids) for (int i = 0; i < value.n; ++i) row.i32(value.ids[i]);
        if (flags) for (int i = 0; i < value.n; ++i) row.i32(value.flags[i]);
    }
};

Result jagged(TTree &tree, std::string_view family, std::string_view mode, int passes) {
    Result result;
    Jagged value;
    const bool full = mode == "full" || mode == "owned";
    Arrays arrays(tree, value, mode != "counter", full);
    for (int pass = 0; pass < passes; ++pass) {
        const auto offset = pass * (tree.GetEntries() + (mode != "counter"));
        for (Long64_t entry = 0; entry < tree.GetEntries(); ++entry) {
            arrays.load(entry);
            if (mode == "filter" && value.n < 2) continue;
            Row row(mode == "filter" || mode == "counter" ? 0 : offset + entry, mode == "owned");
            arrays.consume(row);
            row.finish(result);
        }
        if (family == "mixed") {
            Row row(offset + tree.GetEntries(), false);
            metadata(row, tree);
            row.finish(result);
        }
    }
    tree.ResetBranchAddresses();
    return result;
}

Result rdf(TTree &tree, std::string_view mode, int passes, int threads, unsigned &worker_slots) {
    require(mode == "filter" || mode == "counter", "unsupported RDF selection");
    if (threads > 1) ROOT::EnableImplicitMT(threads);
    ROOT::RDataFrame frame(tree);
    worker_slots = frame.GetNSlots();
    Result result;
    for (int pass = 0; pass < passes; ++pass) {
        std::vector<Result> slots(frame.GetNSlots());
        if (mode == "counter") {
            frame.ForeachSlot([&](unsigned slot, int n) {
                Row row(0, false);
                row.i32(n);
                row.finish(slots[slot]);
            }, {"n"});
        } else {
            frame.Filter([](const ROOT::VecOps::RVec<int> &ids) { return ids.size() >= 2; }, {"ids"})
                .ForeachSlot([&](unsigned slot, const ROOT::VecOps::RVec<int> &ids) {
                    Row row(0, false);
                    row.i32(static_cast<int>(ids.size()));
                    for (int value : ids) row.i32(value);
                    row.finish(slots[slot]);
                }, {"ids"});
        }
        for (const auto &slot : slots) result.merge(slot);
    }
    return result;
}

Result scan(TTree &tree, std::string_view family, const char *branch, std::string_view mode, int passes) {
    const bool narrow = mode == "project";
    const bool owned = mode == "owned";
    if (family == "jagged" || family == "mixed") return jagged(tree, family, mode, passes);
    Result result;
    if (family == "physics") {
        // A split branch exposes the stored energy leaf independently.
        const std::string energy = std::string(branch) + "fE";
        if (narrow && std::string_view(branch).ends_with('.') && tree.GetBranch(energy.c_str())) {
            auto *leaf_branch = tree.GetBranch(energy.c_str());
            double value{};
            require(tree.SetBranchAddress(energy.c_str(), &value) >= 0, "bind split energy");
            for (int pass = 0; pass < passes; ++pass) for (Long64_t i = 0; i < tree.GetEntries(); ++i) {
                require(leaf_branch->GetEntry(i) > 0, "read split energy");
                Row row(pass * tree.GetEntries() + i, false);
                row.f64(value);
                row.finish(result);
            }
            tree.ResetBranchAddresses();
        } else {
            objects<TLorentzVector>(result, tree, branch, passes, owned,
                                    [&](Row &row, const auto &value) { lorentz(row, value, narrow); });
        }
    } else if (family == "vectors") {
        objects<std::vector<TLorentzVector>>(result, tree, branch, passes, owned, [&](Row &row, const auto &value) {
            row.push(value.size(), 0);
            for (const auto &element : value) lorentz(row, element, narrow);
        });
    } else if (family == "clones") {
        const bool unsplit = tree.GetBranch(branch)->GetListOfBranches()->IsEmpty();
        objects<TClonesArray>(result, tree, branch, passes, owned, [&](Row &row, const TClonesArray &value) {
            row.push(value.GetEntriesFast(), 0);
            for (int i = 0; i < value.GetEntriesFast(); ++i) {
                const auto *item = static_cast<const TLorentzVector *>(value.At(i + value.LowerBound()));
                row.push(item != nullptr, 0);
                if (item) lorentz(row, *item, narrow);
            }
        }, unsplit);
    } else if (family == "automatic") {
        objects<RunEvent>(result, tree, branch, passes, owned, [&](Row &row, const RunEvent &value) {
            row.i32(value.ordinal);
            if (!narrow) {
                row.f64(value.energy);
                row.i32(value.run);
                row.push(value.point.channel, 4);
                row.f64(value.point.x);
            }
        });
    } else if (family == "custom1" || family == "custom2") {
        objects<ExternalRecord>(result, tree, branch, passes, owned, [&](Row &row, const ExternalRecord &value) {
            row.i32(value.id);
            if (!narrow) {
                row.f64(value.energy);
                row.f64(value.momentum.X());
                row.f64(value.momentum.Y());
                row.f64(value.momentum.Z());
            }
        });
    } else if (family == "metadata") {
        for (int pass = 0; pass < passes; ++pass) {
            Row row(pass, false);
            metadata(row, tree);
            row.finish(result);
        }
    } else throw std::runtime_error("unknown workload family");
    return result;
}

struct Transport {
    U64 raw = 0, zlib = 0;
};

void text_output(Clock::time_point start, const Result &result, std::optional<U64> fetched,
                 const TTree *verified = nullptr, unsigned worker_slots = 1,
                 const Transport *transport = nullptr) {
    const auto elapsed = std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - start).count();
    std::ifstream status("/proc/self/status");
    std::string line, rss = "null";
    while (std::getline(status, line)) if (line.starts_with("VmHWM:")) rss = std::to_string(std::stoull(line.substr(6)));
    std::cout << "{\"elapsed_ns\":" << elapsed << ",\"rows\":" << result.rows
              << ",\"words\":" << result.words << ",\"logical_bytes\":" << result.bytes
              << ",\"digest\":" << result.digest << ",\"rss_kib\":" << rss
              << ",\"accounted_peak\":null,\"source_fetched_bytes\":"
              << (fetched ? std::to_string(*fetched) : "null") << ",\"worker_slots\":" << worker_slots;
    if (verified) {
        std::cout << ",\"stored_basket_bytes\":" << verified->GetZipBytes()
                  << ",\"uncompressed_basket_bytes\":" << verified->GetTotBytes();
    }
    if (transport) {
        std::cout << ",\"record_transport\":{\"raw\":" << transport->raw
                  << ",\"zlib\":" << transport->zlib << "}";
    }
    std::cout << "}\n";
}

void check_encoding(TFile &file, Long64_t seek, int stored, int decoded, int header,
                    int codec, Transport &observed) {
    require(header > 0 && stored >= header && decoded >= 0, "invalid key extent");
    if (stored - header == decoded) {
        ++observed.raw;
    } else {
        require(codec == 104 && stored - header >= 9 && stored - header < decoded,
                "unexpected compressed record");
        std::array<char, 3> magic{};
        require(!file.ReadBuffer(magic.data(), seek + header, magic.size()) &&
                    magic == std::array<char, 3>{'Z', 'L', 8}, "output is not a ROOT zlib record");
        ++observed.zlib;
    }
}

void check_key(TFile &file, TKey &key, int codec, Transport &observed) {
    check_encoding(file, key.GetSeekKey(), key.GetNbytes(), key.GetObjlen(), key.GetKeylen(), codec, observed);
}

void check_baskets(TFile &file, TBranch &branch, int codec, Transport &observed) {
    for (int i = 0; i < branch.GetWriteBasket(); ++i) {
        const auto seek = branch.GetBasketSeek(i);
        std::array<unsigned char, 16> bytes{};
        require(seek > 0 && !file.ReadBuffer(reinterpret_cast<char *>(bytes.data()), seek, bytes.size()),
                "read output basket key");
        const auto integer = [&](int start, int count) {
            unsigned value = 0;
            for (int index = start; index < start + count; ++index) value = (value << 8) | bytes[index];
            return static_cast<int>(value);
        };
        const int stored = integer(0, 4);
        require(stored == branch.GetBasketBytes()[i], "basket extent differs from its branch index");
        check_encoding(file, seek, stored, integer(6, 4), integer(14, 2), codec, observed);
    }
    for (auto *child : *branch.GetListOfBranches()) {
        check_baskets(file, *static_cast<TBranch *>(child), codec, observed);
    }
}

Result clone_metadata(TTree &input, const char *branch) {
    Result result;
    objects<TClonesArray>(result, input, branch, 1, false, [](Row &row, const TClonesArray &value) {
        row.string(value.GetName());
        row.i32(value.LowerBound());
        row.push(value.GetUniqueID(), 4);
        row.push(value.CanBypassStreamer(), 0);
        row.string(value.GetClass()->GetName());
        for (int i = 0; i < value.GetEntriesFast(); ++i) {
            const auto *item = value.At(i + value.LowerBound());
            if (item) row.push(item->GetUniqueID(), 4);
        }
    }, true);
    return result;
}

void verify(std::string_view family, const char *path, const char *name, const char *branch,
            int codec, const char *source) {
    const auto start = Clock::now();
    auto file = open(path);
    const int settings = file->GetCompressionSettings();
    require(codec == 0 ? settings % 100 == 0 : settings == codec, "file compression setting differs");
    Transport transport;
    if (family == "catalog") {
        const auto result = catalog_read(*file, 1);
        auto *key = file->GetKey("run");
        require(key != nullptr, "missing catalog directory key");
        check_key(*file, *key, codec, transport);
        for (auto *entry : *run_directory(*file).GetListOfKeys()) {
            check_key(*file, *static_cast<TKey *>(entry), codec, transport);
        }
        text_output(start, result, file->GetBytesRead(), nullptr, 1, &transport);
        return;
    }
    auto &output = tree(*file, name);
    if (family == "jagged" || family == "mixed") {
        auto *count = output.GetLeaf("n");
        auto *ids = output.GetLeaf("ids");
        auto *flags = output.GetLeaf("flags");
        require(count && ids && flags && ids->GetLeafCount() == count && flags->GetLeafCount() == count &&
                    output.GetListOfBranches()->GetEntries() == 3,
                "output does not have the declared shared-counter schema");
    } else {
        auto *encoded = output.GetBranch(branch);
        const char *expected = family == "physics" ? "TLorentzVector" : family == "clones" ? "TClonesArray" :
                               family == "vectors" ? "vector<TLorentzVector>" :
                               family == "automatic" ? "RunEvent" : "ExternalRecord";
        const int version = family == "physics" || family == "clones" ? 4 :
                            family == "vectors" ? 6 : family == "custom2" ? 2 : 1;
        require(encoded && std::string_view(encoded->GetClassName()) == expected &&
                    output.GetListOfBranches()->GetEntries() == 1,
                "output class or branch inventory differs");
        if (family == "vectors") {
            auto *element = dynamic_cast<TBranchElement *>(encoded);
            require(element && element->GetClassVersion() == version, "unexpected vector branch version");
        } else {
            bool declared = false;
            std::unique_ptr<TList> streamers(file->GetStreamerInfoList());
            require(streamers != nullptr, "missing output StreamerInfo list");
            for (auto *item : *streamers) {
                auto *info = dynamic_cast<TStreamerInfo *>(item);
                declared |= info && std::string_view(info->GetName()) == expected && info->GetClassVersion() == version;
            }
            require(declared, "output is missing its target class version");
        }
    }
    auto *key = file->GetKey(name);
    require(key != nullptr, "missing output TTree key");
    check_key(*file, *key, codec, transport);
    for (auto *element : *output.GetListOfBranches()) {
        check_baskets(*file, *static_cast<TBranch *>(element), codec, transport);
    }
    const auto result = scan(output, family, branch, "full", 1);
    if (family == "clones") {
        auto original = open(source);
        require(clone_metadata(tree(*original, name), branch) == clone_metadata(output, branch),
                "copied sparse collection metadata differs");
    }
    text_output(start, result, file->GetBytesRead(), &output, 1, &transport);
}

void create_jagged(const char *path, int entries, int batch, std::string_view family) {
    const auto reproducible = std::string(path) + "?reproducible=workload.root";
    TFile file(reproducible.c_str(), "RECREATE", "", 104);
    require(file.IsOpen(), "create jagged fixture");
    TTree tree("events", "");
    Jagged value;
    tree.Branch("n", &value.n, "n/I");
    tree.Branch("ids", value.ids, "ids[n]/I");
    tree.Branch("flags", value.flags, "flags[n]/I");
    if (family == "mixed") {
        tree.GetUserInfo()->SetName("run metadata");
        tree.GetUserInfo()->Add(new TNamed("dataset", "mixed events"));
    }
    tree.SetAutoFlush(batch * 4);
    tree.SetAutoSave(0);
    for (int i = 0; i < entries; ++i) {
        value.n = (i * 17 + i / 11) % LIMIT;
        for (int slot = 0; slot < value.n; ++slot) {
            value.ids[slot] = (i * 73 + slot * 37) % 8192 - 4096;
            value.flags[slot] = (i + slot * 7) % 31 - 15;
        }
        require(tree.Fill() > 0, "fill jagged fixture");
        if ((i + 1) % batch == 0) require(tree.FlushBaskets() >= 0, "flush jagged fixture");
    }
    require(tree.Write() > 0, "finalize jagged fixture");
}

void create_catalog(const char *path, int objects) {
    const auto reproducible = std::string(path) + "?reproducible=catalog.root";
    TFile file(reproducible.c_str(), "RECREATE", "", 104);
    require(file.IsOpen(), "create catalog fixture");
    auto *run = file.mkdir("run");
    require(run && run->cd(), "create run directory");
    for (int index = 0; index < objects; ++index) {
        const auto key = "note-" + std::to_string(index / 2);
        const auto text = "Run metadata item " + std::to_string(index);
        TObjString value(text.c_str());
        require(value.Write(key.c_str()) > 0, "write catalog key");
    }
}

void sync_file(const char *path) {
    const auto fd = ::open(path, O_RDONLY);
    require(fd >= 0, "open output for sync");
    const auto synced = ::fsync(fd);
    const auto closed = ::close(fd);
    require(synced == 0 && closed == 0, "sync and close output");
}

void write(std::string_view family, const char *source, const char *name, const char *branch,
           const char *output, int codec, int batch) {
    const auto start = Clock::now();
    auto input = open(source);
    TFile destination(output, "CREATE", "", codec);
    require(destination.IsOpen(), "create output");
    if (family == "catalog") {
        auto *dir = destination.mkdir("run");
        require(dir != nullptr, "declare output run directory");
        const auto rows = catalog(*input, [&](U64, TKey &key, TObjString &value) {
            require(dir->cd() && value.Write(key.GetName()) > 0, "copy catalog object");
        });
        destination.Close();
        sync_file(output);
        text_output(start, {rows}, input->GetBytesRead());
        return;
    }
    auto &original = tree(*input, name);
    const auto rows = original.GetEntries();
    if (family == "jagged" || family == "mixed") {
        Jagged value;
        Arrays arrays(original, value, true, true);
        TTree result(name, "");
        result.Branch("n", &value.n, "n/I");
        result.Branch("ids", value.ids, "ids[n]/I");
        result.Branch("flags", value.flags, "flags[n]/I");
        if (family == "mixed") {
            result.GetUserInfo()->SetName(original.GetUserInfo()->GetName());
            for (auto *obj : *original.GetUserInfo()) result.GetUserInfo()->Add(obj->Clone());
        }
        result.SetAutoFlush(0);
        result.SetAutoSave(0);
        for (Long64_t i = 0; i < rows; ++i) {
            arrays.load(i);
            require(result.Fill() > 0, "write jagged row");
            if ((i + 1) % batch == 0) require(result.FlushBaskets() >= 0, "flush jagged row");
        }
        require(result.Write() > 0, "write jagged output tree");
        original.ResetBranchAddresses();
    } else {
        original.SetBranchStatus("*", false);
        original.SetBranchStatus((std::string(branch) + "*").c_str(), true);
        auto *selected = original.GetBranch(branch);
        require(selected != nullptr, "select output branch");
        auto *result = original.CloneTree(0);
        require(result != nullptr, "declare output tree");
        result->SetAutoFlush(0);
        result->SetAutoSave(0);
        result->GetBranch(branch)->SetCompressionSettings(codec);
        if (family == "clones") selected->SetAutoDelete(true);
        for (Long64_t i = 0; i < rows; ++i) {
            require(original.GetEntry(i) > 0 && result->Fill() > 0, "copy object row");
            if ((i + 1) % batch == 0) require(result->FlushBaskets() >= 0, "flush object row");
        }
        require(result->Write() > 0, "write object output tree");
    }
    destination.Close();
    sync_file(output);
    text_output(start, {static_cast<U64>(rows)}, input->GetBytesRead());
}

int main(int argc, char **argv) {
    try {
        if (argc == 6 && std::string_view(argv[1]) == "generate") {
            if (std::string_view(argv[5]) == "catalog") create_catalog(argv[2], std::stoi(argv[3]));
            else create_jagged(argv[2], std::stoi(argv[3]), std::stoi(argv[4]), argv[5]);
        } else if (argc == 10 && (std::string_view(argv[1]) == "read" || std::string_view(argv[1]) == "rdf")) {
            const auto start = Clock::now();
            auto file = open(argv[3]);
            if (std::string_view(argv[2]) == "catalog") {
                const auto result = catalog_read(*file, std::stoi(argv[7]));
                text_output(start, result, file->GetBytesRead());
            } else {
                auto &input = tree(*file, argv[4]);
                unsigned worker_slots = 1;
                const bool data_frame = std::string_view(argv[1]) == "rdf";
                const auto result = data_frame
                    ? rdf(input, argv[6], std::stoi(argv[7]), std::stoi(argv[9]), worker_slots)
                    : scan(input, argv[2], argv[5], argv[6], std::stoi(argv[7]));
                const auto fetched = data_frame ? std::nullopt : std::optional<U64>(file->GetBytesRead());
                text_output(start, result, fetched, &input, worker_slots);
            }
        } else if (argc == 9 && std::string_view(argv[1]) == "write") {
            const int codec = std::string_view(argv[7]) == "zlib" ? 104 : 0;
            write(argv[2], argv[3], argv[4], argv[5], argv[6], codec, std::stoi(argv[8]));
        } else if (argc == 8 && std::string_view(argv[1]) == "verify") {
            const int codec = std::string_view(argv[6]) == "zlib" ? 104 : 0;
            verify(argv[2], argv[3], argv[4], argv[5], codec, argv[7]);
        } else throw std::runtime_error("invalid ROOT workload command");
    } catch (const std::exception &error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
