#include <TBranch.h>
#include <TFile.h>
#include <TKey.h>
#include <TList.h>
#include <TROOT.h>
#include <TString.h>
#include <TTree.h>

#include <cstdlib>
#include <dlfcn.h>
#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>

constexpr int first_basket = 128;
constexpr int rows = first_basket + 4'200'000;
constexpr int text_size = 8192;

void require(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

int value(int row) { return row % 16 - 8; }

char text_byte(int index) {
    constexpr unsigned char pattern[]{'A', 0, 0x80, 0xff, 'Z'};
    return static_cast<char>(pattern[index % sizeof(pattern)]);
}

// ROOT calls ZSTD_compressCCtx, which clears advanced parameters. For the
// checksummed fixture only, use the same native context with checksum output.
bool checksummed = false;

template <typename Function> Function zstd_symbol(const char *name) {
    auto function = reinterpret_cast<Function>(dlsym(RTLD_NEXT, name));
    if (!function) std::abort();
    return function;
}

extern "C" std::size_t ZSTD_compressCCtx(void *context, void *output, std::size_t capacity,
                                       const void *input, std::size_t size, int level) {
    if (!checksummed) {
        static const auto original = zstd_symbol<decltype(&ZSTD_compressCCtx)>("ZSTD_compressCCtx");
        return original(context, output, capacity, input, size, level);
    }
    static const auto reset = zstd_symbol<std::size_t (*)(void *, int)>("ZSTD_CCtx_reset");
    static const auto parameter = zstd_symbol<std::size_t (*)(void *, int, int)>("ZSTD_CCtx_setParameter");
    static const auto compress = zstd_symbol<std::size_t (*)(void *, void *, std::size_t, const void *, std::size_t)>("ZSTD_compress2");
    static const auto is_error = zstd_symbol<unsigned (*)(std::size_t)>("ZSTD_isError");
    constexpr int reset_session_and_parameters = 3;
    constexpr int compression_level = 100;
    constexpr int checksum_flag = 201;
    if (is_error(reset(context, reset_session_and_parameters)) ||
        is_error(parameter(context, compression_level, level)) ||
        is_error(parameter(context, checksum_flag, 1))) std::abort();
    return compress(context, output, capacity, input, size);
}

void generate(const std::string &path) {
    TFile file((path + "?reproducible=events.root").c_str(), "RECREATE", "", 505);
    require(!file.IsZombie(), "create Zstandard file");
    {
        TTree tree("events", "");
        int sample = 0;
        tree.Branch("value", &sample, "value/I", 20'000'000);
        for (int row = 0; row < rows; ++row) {
            sample = value(row);
            require(tree.Fill() > 0, "fill Zstandard scalar");
            if (row + 1 == first_basket) require(tree.FlushBaskets() > 0, "flush first basket");
        }
        require(tree.Write() > 0, "write events tree");
    }
    TString description;
    description.Resize(text_size);
    for (int index = 0; index < text_size; ++index) description[index] = text_byte(index);
    require(file.WriteObject(&description, "description") > 0, "write compressed TString");
    const TString tiny("raw");
    require(file.WriteObject(&tiny, "tiny") > 0, "write raw fallback key");
    file.Close();
}

void key(TFile &file, const char *name) {
    auto *key = file.GetKey(name);
    require(key != nullptr, "file key");
    std::cout << "key " << name << ' ' << key->GetSeekKey() << ' ' << key->GetNbytes() << ' '
              << key->GetKeylen() << ' ' << key->GetObjlen() << '\n';
}

void verify(const char *path) {
    TFile file(path, "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "Zstandard file did not reopen normally");
    require(file.GetCompressionSettings() == 505, "Zstandard compression settings");
    std::unique_ptr<TList> streamers(file.GetStreamerInfoList());
    require(streamers && streamers->FindObject("TTree") != nullptr, "StreamerInfo readback");
    std::cout << "streamer " << file.GetSeekInfo() << ' ' << file.GetNbytesInfo() << '\n';
    key(file, "events");
    key(file, "description");
    key(file, "tiny");
    auto *tree = file.Get<TTree>("events");
    require(tree && tree->GetEntries() == rows, "event count");
    auto *branch = tree->GetBranch("value");
    int sample = 0;
    require(branch && tree->SetBranchAddress("value", &sample) == 0, "bind branch");
    for (int row = 0; row < rows; ++row)
        require(branch->GetEntry(row) == sizeof(int) && sample == value(row), "event value");
    require(branch->GetWriteBasket() == 2, "basket count");
    for (int index = 0; index < branch->GetWriteBasket(); ++index) {
        std::cout << "basket " << index << ' ' << branch->GetBasketSeek(index) << ' '
                  << branch->GetBasketBytes()[index] << ' ' << branch->GetBasketEntry()[index] << '\n';
    }
    std::unique_ptr<TString> description(file.Get<TString>("description"));
    require(description && description->Length() == text_size, "TString length");
    for (int index = 0; index < text_size; ++index)
        require((*description)[index] == text_byte(index), "TString byte");
    std::unique_ptr<TString> tiny(file.Get<TString>("tiny"));
    require(tiny && *tiny == "raw", "raw fallback");
}

int main(int argc, char **argv) {
    require(argc == 3 && std::string(gROOT->GetVersion()) == "6.40.04", "pinned ROOT 6.40.04");
    const std::string mode(argv[1]);
    if (mode == "verify") verify(argv[2]);
    else {
        require(mode == "generate" || mode == "generate-checksummed", "producer mode");
        checksummed = mode == "generate-checksummed";
        generate(argv[2]);
    }
}
