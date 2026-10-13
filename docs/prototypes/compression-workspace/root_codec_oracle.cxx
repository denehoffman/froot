// THROWAWAY PROTOTYPE: ROOT producer/readback, never runtime Rust I/O.
#include <RZip.h>
#include <Compression.h>
#include <TROOT.h>
#include <fstream>
#include <filesystem>
#include <vector>
#include <iostream>
#include <iterator>
#include <stdexcept>

namespace fs = std::filesystem;
using Bytes = std::vector<char>;
Bytes read(const fs::path &p) {
  std::ifstream f(p, std::ios::binary);
  if (!f) throw std::runtime_error("cannot read " + p.string());
  return Bytes(std::istreambuf_iterator<char>(f), {});
}
void write(const fs::path &p, const Bytes &b) {
  std::ofstream f(p, std::ios::binary); f.write(b.data(), b.size());
  if (!f) throw std::runtime_error("cannot write " + p.string());
}
unsigned u24(const char *p) {
  return (unsigned char)p[0] | ((unsigned char)p[1] << 8) | ((unsigned char)p[2] << 16);
}
Bytes zip(const Bytes &src, int algorithm, std::size_t chunk) {
  Bytes out;
  for (std::size_t p = 0; p < src.size(); p += chunk) {
    int n = std::min(chunk, src.size() - p), cap = n * 2 + 4096, actual = 0;
    Bytes block(cap);
    R__zipMultipleAlgorithm(6, &n, src.data() + p, &cap, block.data(), &actual,
      static_cast<ROOT::RCompressionSetting::EAlgorithm::EValues>(algorithm));
    if (actual == 0) return {}; // ROOT chooses uncompressed if it cannot shrink.
    block.resize(actual); out.insert(out.end(), block.begin(), block.end());
  }
  return out;
}
int main(int argc, char **argv) {
  try {
    fs::path dir = argv[2]; fs::create_directories(dir);
    std::string mode = argv[1];
    if (mode == "produce") {
      std::cout << "ROOT=" << gROOT->GetVersion() << '\n';
      Bytes repeated(131072), mixed(131072), noise(131072);
      unsigned x = 1234567;
      for (std::size_t i=0;i<repeated.size();++i) {
        repeated[i] = "froot-event-data-0123456789"[i % 26];
        x ^= x << 13; x ^= x >> 17; x ^= x << 5;
        noise[i] = x; mixed[i] = (i % 64 < 48) ? repeated[i] : noise[i];
      }
      for (auto &[name, src] : std::vector<std::pair<std::string,Bytes>>{
          {"repeated",repeated},{"mixed",mixed},{"noise",noise}}) {
        write(dir/(name+".raw"),src);
        for (auto &[codec, alg] : std::vector<std::pair<std::string,int>>{
            {"zlib",1},{"lz4",4},{"zstd",5},{"xz",2}}) {
          auto b = zip(src,alg,32768);
          if (b.empty()) std::cout << name << '/' << codec << " ROOT-raw-fallback\n";
          else { write(dir/(name+"."+codec),b);
            std::cout << name << '/' << codec << " blocks=4 bytes=" << b.size() << '\n'; }
        }
      }
    } else if (mode == "verify") {
      auto encoded = read(dir/(argc>3 ? argv[3] : "rust.zlib")); auto expected=read(dir/"repeated.raw");
      Bytes decoded;
      for (std::size_t p=0;p<encoded.size();) {
        if (encoded.size()-p<9) throw std::runtime_error("short ROOT header");
        int packed=9+u24(encoded.data()+p+3), size=u24(encoded.data()+p+6), actual=0;
        if (packed > int(encoded.size()-p)) throw std::runtime_error("short ROOT block");
        Bytes block(size); R__unzip(&packed,reinterpret_cast<unsigned char*>(encoded.data()+p),
          &size,reinterpret_cast<unsigned char*>(block.data()),&actual);
        if (actual!=size) throw std::runtime_error("ROOT zlib readback failed");
        decoded.insert(decoded.end(),block.begin(),block.end()); p+=packed;
      }
      if (decoded!=expected) throw std::runtime_error("ROOT readback mismatch");
      std::cout << "ROOT readback " << (argc>3 ? argv[3] : "rust.zlib") << ": exact " << decoded.size() << " bytes\n";
    } else throw std::runtime_error("unknown oracle mode");
  } catch (const std::exception &e) { std::cerr << e.what() << '\n'; return 1; }
}
