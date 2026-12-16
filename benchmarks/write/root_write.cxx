// Driven by compare_root.py. The input files are froot's untimed warm-ups.
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TBranch.h>
#include <TFile.h>
#include <TMemFile.h>
#include <TTree.h>

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <fstream>
#include <iostream>
#include <source_location>
#include <stdexcept>
#include <string>
#include <vector>

namespace {
using Clock = std::chrono::steady_clock;
constexpr unsigned clusterEntries = 65536;

void require(bool ok, std::source_location where = std::source_location::current())
{
   if (!ok)
      throw std::runtime_error("ROOT write benchmark failed at line " + std::to_string(where.line()));
}

struct Columns {
   std::vector<std::int32_t> x;
   std::vector<float> y;
   bool operator==(const Columns &) const = default;
};

struct Case {
   std::string dataset;
   unsigned setting, unit, entries;

   Columns read(const char *path) const
   {
      Columns data;
      data.x.resize(entries);
      if (dataset != "ScalarTree")
         data.y.resize(entries);
      if (dataset == "RNTuple") {
         auto reader = ROOT::RNTupleReader::Open("events", path);
         require(reader->GetNEntries() == entries);
         const auto &desc = reader->GetDescriptor();
         using Type = ROOT::ENTupleColumnType;
         require(desc.GetColumnDescriptor(0).GetType() == Type::kInt32);
         require(desc.GetColumnDescriptor(1).GetType() == Type::kReal32);
         for (const auto &cluster : desc.GetClusterIterable()) {
            const auto n = cluster.GetNEntries();
            require(n == std::min<std::uint64_t>(clusterEntries, entries - cluster.GetFirstEntryIndex()));
            for (auto column : {0, 1}) {
               require(cluster.GetColumnRange(column).GetCompressionSettings() == setting);
               auto remaining = n;
               for (const auto &page : cluster.GetPageRange(column).GetPageInfos()) {
                  require(page.HasChecksum() && page.GetNElements() == std::min<std::uint64_t>(unit, remaining));
                  remaining -= page.GetNElements();
               }
               require(remaining == 0);
            }
         }
         auto x = reader->GetView<std::int32_t>("x");
         auto y = reader->GetView<float>("y");
         for (auto i : reader->GetEntryRange()) {
            data.x[i] = x(i);
            data.y[i] = y(i);
         }
      } else {
         TFile file(path);
         auto *tree = file.Get<TTree>("events");
         require(tree && tree->GetEntries() == entries);
         std::int32_t x;
         float y;
         require(tree->SetBranchAddress("x", &x) == 0);
         if (!data.y.empty())
            require(tree->SetBranchAddress("y", &y) == 0);
         auto checkBranch = [&](const char *name) {
            auto *branch = tree->GetBranch(name);
            require(branch && branch->GetCompressionSettings() == static_cast<int>(setting));
            require(branch->GetWriteBasket() == static_cast<int>((entries + unit - 1) / unit));
            for (int i = 0; i < branch->GetWriteBasket(); ++i)
               require(branch->GetBasketEntry()[i] == i * unit);
         };
         checkBranch("x");
         if (!data.y.empty())
            checkBranch("y");
         for (unsigned i = 0; i < entries; ++i) {
            require(tree->GetEntry(i) > 0);
            data.x[i] = x;
            if (!data.y.empty())
               data.y[i] = y;
         }
      }
      return data;
   }

   void writeTree(TFile &file, const Columns &data) const
   {
      TTree tree("events", "", 99, &file);
      tree.SetAutoFlush(0);
      tree.SetAutoSave(0);
      tree.SetImplicitMT(false);
      std::int32_t x;
      float y;
      // Leave room for basket headers and flush at the exact row boundary.
      tree.Branch("x", &x, "x/I", unit * 4 + 1024);
      if (!data.y.empty())
         tree.Branch("y", &y, "y/F", unit * 4 + 1024);
      for (unsigned i = 0; i < entries; ++i) {
         x = data.x[i];
         if (!data.y.empty())
            y = data.y[i];
         require(tree.Fill() >= 0);
         if ((i + 1) % unit == 0)
            require(tree.FlushBaskets(false) >= 0);
      }
      require(tree.FlushBaskets(false) >= 0 && tree.Write() > 0);
   }

   void writeNTuple(TFile &file, const Columns &data) const
   {
      auto model = ROOT::RNTupleModel::Create();
      auto x = model->MakeField<std::int32_t>("x");
      auto y = model->MakeField<float>("y");
      using Type = ROOT::ENTupleColumnType;
      model->GetMutableField("x").SetColumnRepresentatives({{Type::kInt32}});
      model->GetMutableField("y").SetColumnRepresentatives({{Type::kReal32}});
      ROOT::RNTupleWriteOptions options;
      options.SetCompression(setting);
      options.SetInitialUnzippedPageSize(unit * 4);
      options.SetMaxUnzippedPageSize(unit * 4);
      options.SetEnablePageChecksums(true);
      options.SetEnableSamePageMerging(false);
      options.SetUseImplicitMT(ROOT::RNTupleWriteOptions::EImplicitMT::kOff);
      auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
      for (unsigned i = 0; i < entries; ++i) {
         *x = data.x[i];
         *y = data.y[i];
         writer->Fill();
         if ((i + 1) % clusterEntries == 0)
            writer->CommitCluster();
      }
   }

   void measure(const char *path, unsigned samples) const
   {
      const auto data = read(path);
      std::vector<double> times;
      Long64_t size = 0;
      for (unsigned trial = 0; trial <= samples; ++trial) {
         const auto start = Clock::now();
         TMemFile file("events.root", "RECREATE", "", setting);
         require(!file.IsZombie());
         if (dataset == "RNTuple")
            writeNTuple(file, data);
         else
            writeTree(file, data);
         file.Close();
         const auto elapsed = Clock::now() - start;
         require(!file.TestBit(TFile::kWriteError));
         if (trial == 0) {
            size = file.GetEND();
            require(size > 0);
            std::vector<char> buffer(size);
            require(file.CopyTo(buffer.data(), size) == size);
            std::ofstream out("warmup.root", std::ios::binary);
            out.write(buffer.data(), size);
            out.close();
            require(out.good() && read("warmup.root") == data);
         } else {
            require(file.GetEND() == size);
            times.push_back(std::chrono::duration<double, std::micro>(elapsed).count());
         }
      }
      std::sort(times.begin(), times.end());
      std::cout << path << ',' << times[samples / 2] << ',' << size << std::endl;
   }
};
} // namespace

int main()
{
   Case job;
   unsigned samples;
   std::string filename;
   while (std::cin >> filename >> job.dataset >> job.setting >> job.unit >> job.entries >> samples) {
      require(job.unit && job.entries && samples % 2 == 1);
      job.measure(filename.c_str(), samples);
   }
   require(std::cin.eof());
}
