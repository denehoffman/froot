#include <TBranch.h>
#include <TBufferFile.h>
#include <TFile.h>
#include <TLeaf.h>
#include <TROOT.h>
#include <TTree.h>

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <fstream>
#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

using Clock = std::chrono::steady_clock;

static std::int64_t elapsed(Clock::time_point start) {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - start).count();
}

static void require(bool condition, const char *message) {
    if (!condition) throw std::runtime_error(message);
}

static Int_t expected_value(std::uint64_t entry) {
    return static_cast<Int_t>((entry * 73 + 19) % 8192) - 4096;
}

struct Reduction {
    std::uint64_t entries = 0;
    std::int64_t sum = 0;
    std::int64_t weighted_sum = 0;

    void add(Int_t value) {
        sum += value;
        weighted_sum += static_cast<std::int64_t>(++entries) * value;
    }

    void print() const {
        std::cout << "{\"entries\":" << entries << ",\"sum\":" << sum
                  << ",\"weighted_sum\":" << weighted_sum << '}';
    }
};

static std::uint64_t proc_number(const char *path, const std::string &key) {
    std::ifstream input(path);
    for (std::string word; input >> word;) {
        if (word == key) {
            std::uint64_t result;
            if (input >> result) return result;
            break;
        }
        std::getline(input, word);
    }
    throw std::runtime_error("missing Linux proc metric " + key);
}

struct Storage {
    std::uint64_t read = proc_number("/proc/self/io", "read_bytes:");
    std::uint64_t write = proc_number("/proc/self/io", "write_bytes:");
};

static std::unique_ptr<TFile> open(const std::string &path, const char *mode, int compression = 104) {
    std::unique_ptr<TFile> file(TFile::Open(path.c_str(), mode, "", compression));
    require(file && !file->IsZombie() && !file->TestBit(TFile::kRecovered), "invalid ROOT file");
    return file;
}

static TTree &tree_in(TFile &file, Long64_t entries) {
    auto *tree = file.Get<TTree>("events");
    require(tree && std::string(tree->ClassName()) == "TTree", "missing ordinary events tree");
    require(tree->GetEntries() == entries, "incorrect tree entry count");
    return *tree;
}

struct WritePhases {
    std::int64_t setup_ns;
    std::int64_t finish_ns;
};

static WritePhases write(const std::string &path, const std::vector<Int_t> &values, int batch,
                         int compression, bool fixture, Clock::time_point start) {
    auto file = open(fixture ? path + "?reproducible=primitives.root" : path, "CREATE", compression);
    TTree tree("events", "");
    tree.SetAutoFlush(0);
    tree.SetAutoSave(0);
    Int_t value = 0, unused = 0;
    const int basket_bytes = batch * sizeof(Int_t) + 1024;
    require(tree.Branch("value", &value, "value/I", basket_bytes), "could not declare value branch");
    if (fixture) {
        require(tree.Branch("unused", &unused, "unused/I", basket_bytes), "could not declare unused branch");
    }
    const auto setup_ns = elapsed(start);
    for (std::size_t entry = 0; entry < values.size(); ++entry) {
        value = values[entry];
        unused = value ^ 0x55;
        require(tree.Fill() >= 0, "ROOT failed to fill tree");
        if ((entry + 1) % batch == 0) require(tree.FlushBaskets() >= 0, "ROOT failed to flush baskets");
    }
    const auto finish = Clock::now();
    require(tree.Write() > 0, "ROOT failed to write tree");
    tree.SetDirectory(nullptr);
    file->Close();
    const auto finish_ns = elapsed(finish);
    require(!file->TestBit(TFile::kWriteError), "ROOT failed to close or synchronize file");
    return {setup_ns, finish_ns};
}

static void verify(const std::string &path, Long64_t entries, int batch, int compression, bool fixture) {
    auto file = open(path, "READ");
    require(file->GetEND() > 0 && file->GetEND() <= file->GetSize()
        && file->GetSeekFree() > 0 && file->GetSeekInfo() > 0, "invalid finalized ROOT extent or metadata");
    require(file->GetCompressionSettings() == compression, "incorrect compression setting");
    require(file->GetListOfKeys()->GetSize() == 1, "unexpected file keys");
    auto &tree = tree_in(*file, entries);
    require(tree.GetListOfBranches()->GetEntries() == (fixture ? 2 : 1), "incorrect branch inventory");
    Reduction reduction;
    std::cout << "{\"finalized\":true,\"tree_class\":\"TTree\",\"logical_file_end\":" << file->GetEND()
              << ",\"file_version\":" << file->GetVersion()
              << ",\"compression_settings\":" << file->GetCompressionSettings() << ",\"branches\":{";
    for (auto name : fixture ? std::vector<const char *>{"value", "unused"} : std::vector<const char *>{"value"}) {
        auto *branch = tree.GetBranch(name);
        auto *leaf = branch ? branch->GetLeaf(name) : nullptr;
        require(leaf && std::string(leaf->GetTypeName()) == "Int_t" && leaf->GetLenStatic() == 1
            && !leaf->GetLeafCount() && branch->GetListOfLeaves()->GetEntries() == 1
            && branch->GetEntries() == entries, "incorrect i32 branch schema");
        const bool primary = std::string(name) == "value";
        Int_t actual;
        branch->SetAddress(&actual);
        for (Long64_t index = 0; index < entries; ++index) {
            require(branch->GetEntry(index) > 0, "ROOT failed to read a stored entry");
            const auto expected = expected_value(index);
            require(actual == (primary ? expected : expected ^ 0x55), "stored value differs");
            if (primary) reduction.add(actual);
        }
        const auto baskets = branch->GetWriteBasket();
        require(baskets == (entries + batch - 1) / batch, "basket count differs from requested layout");
        Long64_t stored = 0;
        for (int basket = 0; basket < baskets; ++basket) {
            require(branch->GetBasketEntry()[basket] == static_cast<Long64_t>(basket) * batch
                && branch->GetBasketSeek(basket) > 0 && branch->GetBasketBytes()[basket] > 0,
                "invalid basket positions or entry boundaries");
            stored += branch->GetBasketBytes()[basket];
        }
        require(stored == branch->GetZipBytes(), "inconsistent stored basket total");
        if (!primary) std::cout << ',';
        std::cout << '"' << name << "\":{\"type\":\"i32\",\"entries\":" << entries
                  << ",\"baskets\":" << baskets << ",\"stored_basket_bytes\":" << branch->GetZipBytes()
                  << ",\"uncompressed_basket_bytes\":" << branch->GetTotBytes() << '}';
    }
    std::cout << "},\"reduction\":";
    reduction.print();
    std::cout << "}\n";
}

int main(int argc, char **argv) try {
    require(argc == 6 && std::string(gROOT->GetVersion()) == "6.40.04", "expected ROOT 6.40.04 and five arguments");
    if (ROOT::IsImplicitMTEnabled()) ROOT::DisableImplicitMT();
    const std::string mode(argv[1]), path(argv[2]);
    const auto entries = std::stoll(argv[3]);
    const auto batch = std::stoi(argv[4]), compression = 100 + std::stoi(argv[5]);
    if (mode == "verify-output" || mode == "verify-fixture") {
        verify(path, entries, batch, compression, mode == "verify-fixture");
        return 0;
    }
    Reduction reduction;
    std::int64_t duration = 0, setup = 0, first_batch = 0, finish = 0;
    std::int64_t prepare = 0, fetched = 0, requests = 0;
    Storage before, after;
    if (mode == "read") {
        before = Storage{};
        const auto start = Clock::now();
        auto file = open(path, "READ");
        auto &tree = tree_in(*file, entries);
        tree.SetCacheSize(0);
        auto *branch = tree.GetBranch("value");
        require(branch, "missing selected value branch");
        TBufferFile buffer(TBuffer::kWrite);
        setup = elapsed(start);
        for (Long64_t next = 0; next < entries;) {
            const auto rows = branch->GetBulkRead().GetBulkEntries(next, buffer);
            require(rows > 0 && rows <= entries - next, "ROOT bulk read returned an invalid range");
            for (int row = 0; row < rows; ++row) {
                Int_t value;
                std::memcpy(&value, buffer.GetCurrent() + row * sizeof(value), sizeof(value));
                reduction.add(value);
            }
            if (!first_batch) first_batch = elapsed(start);
            next += rows;
        }
        duration = elapsed(start);
        requests = file->GetReadCalls();
        fetched = file->GetBytesRead();
        after = Storage{};
    } else {
        require(mode == "write" || mode == "generate", "invalid operation");
        const auto start_prepare = Clock::now();
        std::vector<Int_t> values(entries);
        for (Long64_t entry = 0; entry < entries; ++entry) {
            values[entry] = expected_value(entry);
            reduction.add(values[entry]);
        }
        prepare = elapsed(start_prepare);
        before = Storage{};
        const auto start = Clock::now();
        const auto phases = write(path, values, batch, compression, mode == "generate", start);
        duration = elapsed(start);
        setup = phases.setup_ns;
        finish = phases.finish_ns;
        after = Storage{};
    }
    const auto rss = proc_number("/proc/self/status", "VmHWM:");
    std::cout << "{\"elapsed_ns\":" << duration << ",\"setup_ns\":" << setup
              << ",\"first_batch_ns\":" << (mode == "read" ? std::to_string(first_batch) : "null")
              << ",\"finish_ns\":" << (mode == "read" ? "null" : std::to_string(finish))
              << ",\"input_preparation_ns\":"
              << (mode == "read" ? "null" : std::to_string(prepare)) << ",\"rss_kib\":" << rss
              << ",\"storage_read_bytes\":" << after.read - before.read
              << ",\"storage_write_bytes\":" << after.write - before.write
              << ",\"source_requested_bytes\":null,\"source_fetched_bytes\":"
              << (mode == "read" ? std::to_string(fetched) : "null") << ",\"source_requests\":"
              << (mode == "read" ? std::to_string(requests) : "null")
              << ",\"accounted_peak_bytes\":null,\"reduction\":";
    reduction.print();
    std::cout << "}\n";
} catch (const std::exception &error) {
    std::cerr << error.what() << '\n';
    return 1;
}
