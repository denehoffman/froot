#include <ROOT/RColumn.hxx>
#include <ROOT/RDataFrame.hxx>
#include <ROOT/RField.hxx>
#include <ROOT/RNTuple.hxx>
#include <ROOT/RNTupleAttrReading.hxx>
#include <ROOT/RNTupleAttrWriting.hxx>
#include <ROOT/RNTupleDS.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <ROOT/RVec.hxx>
#include <TFile.h>
#include <TKey.h>
#include <TVector3.h>

#include <algorithm>
#include <array>
#include <bit>
#include <chrono>
#include <cstdint>
#include <fcntl.h>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <optional>
#include <stdexcept>
#include <string>
#include <unistd.h>
#include <vector>

namespace {
using Clock = std::chrono::steady_clock;
using U64 = std::uint64_t;
using Hits = std::vector<std::array<std::int32_t, 2>>;
using RDFHits = ROOT::VecOps::RVec<Hits::value_type>;
constexpr unsigned storedBit = 1U << 20;
constexpr unsigned persistedBits = ~unsigned(TObject::kIsOnHeap | TObject::kNotDeleted);

enum class Family { Native, Streamed, Attributes };

void require(bool condition, const char *message)
{
   if (!condition)
      throw std::runtime_error(message);
}

Family familyNamed(std::string_view name)
{
   if (name == "native")
      return Family::Native;
   if (name == "streamed")
      return Family::Streamed;
   require(name == "attributes", "unknown workload");
   return Family::Attributes;
}

struct Reduction {
   U64 entries = 0, words = 0, bytes = 0, digest = 0;

   struct Row {
      Reduction &result;
      U64 hash;
      void add(U64 value, unsigned width)
      {
         hash = hash * 1000003 ^ (value + width);
         ++result.words;
         result.bytes += width;
      }
      void integer(std::int32_t value) { add(static_cast<std::uint32_t>(value), 4); }
      void real(double value) { add(std::bit_cast<U64>(value), 8); }
      void finish() { ++result.entries; result.digest += hash; }
   };
   Row row(U64 entry) { return {*this, entry + 1}; }
   void json() const
   {
      std::cout << "{\"entries\":" << entries << ",\"words\":" << words
                << ",\"logical_bytes\":" << bytes << ",\"digest\":" << digest << '}';
   }
};

std::int32_t identifier(U64 entry) { return static_cast<int>(entry * 73 % 8192) - 4096; }
std::int32_t code(U64 row) { return static_cast<int>(row * 7 % 257) - 128; }
U64 attributeEnd(U64 row, U64 size) { return row % 5 == 0 ? row * 11 : std::min(size, (row + 1) * 11); }

Hits generateHits(U64 entry)
{
   Hits hits;
   for (unsigned slot = 0; slot < (entry * 17 + entry / 11) % 6; ++slot) {
      const auto first = identifier(entry) + static_cast<int>(slot);
      hits.push_back({first, -first - 1});
   }
   return hits;
}

void generatePosition(TVector3 &position, U64 entry)
{
   const double value = entry;
   position.SetXYZ(value * .25 - 150, -value * .5 + .25, value * .125);
   position.SetUniqueID(entry % 997 + 1);
   position.SetBit(storedBit, entry % 2 != 0);
}

template <class Collection>
void addNative(Reduction &sum, U64 entry, std::int32_t id, const Collection *hits)
{
   auto row = sum.row(entry);
   row.integer(id);
   if (hits) {
      row.add(hits->size(), 8);
      for (const auto &pair : *hits) {
         row.integer(pair[0]);
         row.integer(pair[1]);
      }
   }
   row.finish();
}

void addPosition(Reduction &sum, U64 entry, const TVector3 &position, bool project)
{
   auto row = sum.row(entry);
   row.real(position.X());
   if (!project) {
      row.real(position.Y());
      row.real(position.Z());
      row.add(position.GetUniqueID(), 4);
      row.add(position.TestBits(persistedBits), 4);
   }
   row.finish();
}

void addAttribute(Reduction &sum, U64 entry, U64 start, U64 end, std::int32_t value)
{
   auto row = sum.row(entry);
   row.add(start, 8);
   row.add(end, 8);
   row.integer(value);
   row.finish();
}

ROOT::RNTupleReadOptions readOptions()
{
   ROOT::RNTupleReadOptions options;
   options.SetClusterCache(ROOT::RNTupleReadOptions::EClusterCache::kOff);
   options.SetUseImplicitMT(ROOT::RNTupleReadOptions::EImplicitMT::kOff);
   return options;
}

std::unique_ptr<ROOT::RNTupleReader> open(const char *path)
{
   return ROOT::RNTupleReader::Open("events", path, readOptions());
}

struct Output {
   std::unique_ptr<TFile> file;
   std::unique_ptr<ROOT::RNTupleWriter> writer;
   std::shared_ptr<std::int32_t> id, quality;
   std::shared_ptr<Hits> hits;
   std::shared_ptr<TVector3> position;
   std::optional<ROOT::Experimental::RNTupleAttrSetWriterHandle> attributes;
   U64 rows = 0, batch;

   Output(const std::string &path, Family family, U64 target) : file(TFile::Open(path.c_str(), "NEW")), batch(target)
   {
      require(file && !file->IsZombie(), "could not create ROOT destination");
      auto model = ROOT::RNTupleModel::Create();
      if (family == Family::Streamed) {
         model->AddField(std::make_unique<ROOT::RStreamerField>("position", "TVector3"));
         position = model->GetDefaultEntry().GetPtr<TVector3>("position");
      } else {
         id = model->MakeField<std::int32_t>("id");
         if (family == Family::Native)
            hits = model->MakeField<Hits>("hits");
      }
      ROOT::RNTupleWriteOptions options;
      options.SetCompression(104);
      options.SetInitialUnzippedPageSize(1024);
      options.SetMaxUnzippedPageSize(1024);
      options.SetEnableSamePageMerging(false);
      writer = ROOT::RNTupleWriter::Append(std::move(model), "events", *file, options);
      if (family == Family::Attributes) {
         auto model = ROOT::RNTupleModel::Create();
         quality = model->MakeField<std::int32_t>("code");
         attributes = writer->CreateAttributeSet(std::move(model), "quality");
      }
   }

   void fill()
   {
      writer->Fill();
      if (++rows % batch == 0)
         writer->CommitCluster();
   }

   void finish()
   {
      writer.reset();
      file->Write();
      file->Close();
   }
};

void syncFile(const char *path)
{
   const int fd = ::open(path, O_RDWR | O_CLOEXEC);
   require(fd >= 0, "open for file sync failed");
   const int synced = ::fsync(fd);
   const int closed = ::close(fd);
   require(synced == 0 && closed == 0, "file synchronization or close failed");
}

void generate(Family family, const char *path, U64 count, U64 batch)
{
   Output out(std::string(path) + "?reproducible=rntuple-benchmark.root", family, batch);
   auto fillUntil = [&](U64 end) {
      while (out.rows < end) {
         if (out.position)
            generatePosition(*out.position, out.rows);
         else
            *out.id = identifier(out.rows);
         if (out.hits)
            *out.hits = generateHits(out.rows);
         out.fill();
      }
   };
   if (out.attributes) {
      for (U64 start = 0, row = 0; start < count; start += 11, ++row) {
         fillUntil(start);
         auto range = (*out.attributes)->BeginRange();
         fillUntil(attributeEnd(row, count));
         *out.quality = code(row);
         (*out.attributes)->CommitRange(std::move(range));
      }
   }
   fillUntil(count);
   out.finish();
}

Reduction consume(ROOT::RNTupleReader &input, Family family, bool project, Output *out, bool verify)
{
   Reduction sum;
   const auto count = input.GetNEntries();
   if (family == Family::Streamed) {
      const auto position = input.GetModel().GetDefaultEntry().GetPtr<TVector3>("position");
      for (U64 entry = 0; entry < count; ++entry) {
         input.LoadEntry(entry);
         if (verify) {
            TVector3 expected;
            generatePosition(expected, entry);
            require(position->X() == expected.X() && position->Y() == expected.Y() &&
                    position->Z() == expected.Z() && position->GetUniqueID() == expected.GetUniqueID() &&
                    position->TestBits(persistedBits) == expected.TestBits(persistedBits), "incorrect streamed value");
         }
         addPosition(sum, entry, *position, project);
         if (out) {
            out->position->SetXYZ(position->X(), position->Y(), position->Z());
            out->position->SetUniqueID(position->GetUniqueID());
            out->position->ResetBit(persistedBits);
            out->position->SetBit(position->TestBits(persistedBits));
            out->fill();
         }
      }
      return sum;
   }

   if (family == Family::Native && !project) {
      auto ids = input.GetView<std::int32_t>("id");
      auto hits = input.GetView<Hits>("hits");
      for (U64 entry = 0; entry < count; ++entry) {
         const auto id = ids(entry);
         const auto &values = hits(entry);
         require(!verify || (id == identifier(entry) && values == generateHits(entry)), "incorrect native value");
         addNative(sum, entry, id, &values);
         if (out) {
            *out->id = id;
            *out->hits = values;
            out->fill();
         }
      }
      return sum;
   }

   if (family == Family::Attributes && project) {
      auto attrs = input.OpenAttributeSet("quality");
      for (auto entry : attrs->GetAttributesInRange(count / 4, 3 * count / 4)) {
         auto row = sum.row(entry);
         row.add(entry, 8);
         row.finish();
      }
      return sum;
   }

   auto ids = input.GetView<std::int32_t>("id");
   U64 next = 0;
   auto fillUntil = [&](U64 end) {
      while (next < end) {
         auto value = ids(next);
         require(!verify || value == identifier(next), "incorrect owner id");
         addNative<Hits>(sum, next, value, nullptr);
         if (out) {
            *out->id = value;
            out->fill();
         }
         ++next;
      }
   };
   if (family == Family::Attributes) {
      auto attrs = input.OpenAttributeSet("quality");
      auto entry = attrs->CreateEntry();
      auto stored = entry->GetPtr<std::int32_t>("code");
      require(!verify || attrs->GetNEntries() == (count + 10) / 11, "incorrect linked row count");
      for (U64 row = 0; row < attrs->GetNEntries(); ++row) {
         const auto range = attrs->LoadEntry(row, *entry);
         const auto start = range.GetStart(), end = start + range.GetLength();
         require(start >= next && start <= end && end <= count, "unrepresentable attribute range");
         require(!verify || (start == row * 11 && end == attributeEnd(row, count) && *stored == code(row)),
                 "incorrect linked row");
         fillUntil(start);
         if (out) {
            auto outputRange = (*out->attributes)->BeginRange();
            fillUntil(end);
            *out->quality = *stored;
            (*out->attributes)->CommitRange(std::move(outputRange));
         } else {
            fillUntil(end);
         }
         addAttribute(sum, count + row, start, end, *stored);
      }
   }
   fillUntil(count);
   return sum;
}

void verifyCompressedPage(std::ifstream &file, U64 start, U64 stored, U64 packed)
{
   U64 decoded = 0;
   for (U64 position = 0; position < stored;) {
      std::array<unsigned char, 9> header{};
      require(stored - position >= header.size(), "truncated compression frame");
      file.seekg(start + position);
      file.read(reinterpret_cast<char *>(header.data()), header.size());
      require(file.good() && header[0] == 'Z' && header[1] == 'L' && header[2] == 8,
              "page uses an unexpected codec");
      auto size = [&](unsigned index) {
         return header[index] | (unsigned(header[index + 1]) << 8) | (unsigned(header[index + 2]) << 16);
      };
      const U64 frame = header.size() + size(3);
      const U64 output = size(6);
      require(frame <= stored - position && frame < output && output <= packed - decoded,
              "invalid compression frame extents");
      position += frame;
      decoded += output;
   }
   require(decoded == packed, "compression frames do not cover the complete page");
}

void inventory(const ROOT::RNTupleDescriptor &desc, std::ifstream &file, U64 fileEnd)
{
   std::cout << "{\"entries\":" << desc.GetNEntries() << ",\"cluster_groups\":[";
   bool firstGroup = true;
   for (const auto &group : desc.GetClusterGroupIterable()) {
      const auto &locator = group.GetPageListLocator();
      const auto offset = locator.GetPosition<U64>();
      const auto stored = locator.GetNBytesOnStorage();
      require(offset <= fileEnd && stored <= fileEnd - offset, "page list outside the ROOT file");
      if (!firstGroup)
         std::cout << ',';
      firstGroup = false;
      std::cout << "{\"list_offset\":" << offset << ",\"stored_bytes\":" << stored
                << ",\"decoded_bytes\":" << group.GetPageListLength() << '}';
   }
   std::cout << "],\"fields\":[";
   for (unsigned id = 0; id + 1 < desc.GetNFields(); ++id) {
      const auto &field = desc.GetFieldDescriptor(id);
      if (id)
         std::cout << ',';
      const auto checksum = field.GetTypeChecksum();
      std::cout << "{\"id\":" << id << ",\"parent\":" << field.GetParentId()
                << ",\"name\":" << std::quoted(field.GetFieldName()) << ",\"type\":" << std::quoted(field.GetTypeName())
                << ",\"role\":" << int(field.GetStructure()) << ",\"type_version\":" << field.GetTypeVersion()
                << ",\"type_checksum\":" << (checksum ? std::to_string(*checksum) : "null") << '}';
   }
   std::cout << "],\"columns\":[";
   for (unsigned id = 0; id < desc.GetNPhysicalColumns(); ++id) {
      const auto &column = desc.GetColumnDescriptor(id);
      if (id)
         std::cout << ',';
      std::cout << "{\"id\":" << id << ",\"field\":" << column.GetFieldId()
                << ",\"type\":" << int(column.GetType()) << ",\"bits\":" << column.GetBitsOnStorage() << '}';
   }
   std::cout << "],\"clusters\":[";
   std::vector<ROOT::DescriptorId_t> clusters;
   for (const auto &cluster : desc.GetClusterIterable())
      clusters.push_back(cluster.GetId());
   std::sort(clusters.begin(), clusters.end(), [&](auto left, auto right) {
      return desc.GetClusterDescriptor(left).GetFirstEntryIndex() < desc.GetClusterDescriptor(right).GetFirstEntryIndex();
   });
   U64 next = 0, storedTotal = 0, packedTotal = 0;
   for (auto id : clusters) {
      const auto &cluster = desc.GetClusterDescriptor(id);
      require(cluster.GetFirstEntryIndex() == next && cluster.GetNEntries() != 0, "invalid cluster coverage");
      if (next)
         std::cout << ',';
      std::cout << "{\"first\":" << next << ",\"entries\":" << cluster.GetNEntries() << ",\"columns\":[";
      next += cluster.GetNEntries();
      for (unsigned column = 0; column < desc.GetNPhysicalColumns(); ++column) {
         const auto &pages = cluster.GetPageRange(column).GetPageInfos();
         const auto bitsPerElement = desc.GetColumnDescriptor(column).GetBitsOnStorage();
         const auto settings = cluster.GetColumnRange(column).GetCompressionSettings();
         require(pages.empty() || settings == 104, "incorrect column compression settings");
         U64 elements = 0, stored = 0, packed = 0, compressed = 0, checksums = 0;
         for (const auto &page : pages) {
            const auto &locator = page.GetLocator();
            const auto bytes = locator.GetNBytesOnStorage();
            const auto offset = locator.GetPosition<U64>();
            const auto unpacked = (U64(page.GetNElements()) * bitsPerElement + 7) / 8;
            require(bytes && bytes <= unpacked && offset <= fileEnd &&
                    U64(bytes) + (page.HasChecksum() ? 8 : 0) <= fileEnd - offset, "invalid stored page extent");
            if (bytes < unpacked)
               verifyCompressedPage(file, offset, bytes, unpacked);
            stored += bytes;
            packed += unpacked;
            elements += page.GetNElements();
            compressed += bytes < unpacked;
            checksums += page.HasChecksum();
         }
         if (column)
            std::cout << ',';
         std::cout << "{\"settings\":" << (settings ? std::to_string(*settings) : "null")
                   << ",\"pages\":" << pages.size() << ",\"elements\":" << elements
                   << ",\"stored_bytes\":" << stored << ",\"packed_bytes\":" << packed
                   << ",\"compressed_pages\":" << compressed << ",\"checksummed_pages\":" << checksums << '}';
         storedTotal += stored;
         packedTotal += packed;
      }
      std::cout << "]}";
   }
   require(next == desc.GetNEntries(), "incomplete cluster coverage");
   std::cout << "],\"stored_page_bytes\":" << storedTotal << ",\"packed_page_bytes\":" << packedTotal << '}';
}

void verify(Family family, const char *path, U64 expected)
{
   TFile file(path);
   require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetNkeys() == 1,
           "not a finalized single-key ROOT file");
   const auto *key = file.GetKey("events");
   require(key && std::string_view(key->GetClassName()) == "ROOT::RNTuple", "incorrect ordinary key");
   const auto *anchor = file.Get<ROOT::RNTuple>("events");
   const U64 end = file.GetEND();
   require(anchor && anchor->GetSeekHeader() <= end && anchor->GetNBytesHeader() <= end - anchor->GetSeekHeader() &&
           anchor->GetSeekFooter() <= end && anchor->GetNBytesFooter() <= end - anchor->GetSeekFooter(),
           "invalid envelope extents");
   auto input = open(path);
   const auto &desc = input->GetDescriptor();
   require(input->GetNEntries() == expected, "incorrect readback entry count");
   require(desc.GetNAttributeSets() == unsigned(family == Family::Attributes), "incorrect links");
   require(desc.GetNFields() == (family == Family::Native ? 5 : 2), "incorrect native or streamed schema");
   if (family == Family::Streamed) {
      const auto &position = desc.GetFieldDescriptor(desc.FindFieldId("position"));
      require(position.GetStructure() == ROOT::ENTupleStructure::kStreamer && position.GetTypeName() == "TVector3" &&
              position.GetTypeVersion() == 3 && position.GetTypeChecksum() == 2880880158u, "incorrect streamer declaration");
   } else {
      require(desc.GetFieldDescriptor(desc.FindFieldId("id")).GetTypeName() == "std::int32_t",
              "incorrect native id type");
      if (family == Family::Native)
         require(desc.GetFieldDescriptor(desc.FindFieldId("hits")).GetTypeName() ==
                 "std::vector<std::array<std::int32_t,2>>", "incorrect native hits type");
   }
   const auto reduction = consume(*input, family, false, nullptr, true);
   std::cout << "{\"finalized\":true,\"container_end\":" << file.GetEND()
             << ",\"header_bytes\":" << anchor->GetNBytesHeader()
             << ",\"footer_bytes\":" << anchor->GetNBytesFooter()
             << ",\"reduction\":";
   reduction.json();
   std::cout << ",\"dataset\":";
   std::ifstream bytes(path, std::ios::binary);
   inventory(desc, bytes, end);
   if (family == Family::Attributes) {
      const auto &link = *desc.GetAttrSetIterable().begin();
      require(link.GetName() == "quality" && link.GetSchemaVersionMajor() == 1 && link.GetSchemaVersionMinor() == 0,
              "incorrect linked set identity");
      const auto &locator = link.GetAnchorLocator();
      require(locator.GetPosition<U64>() <= end && locator.GetNBytesOnStorage() <= end - locator.GetPosition<U64>(),
              "invalid linked anchor extent");
      const auto set = input->OpenAttributeSet("quality");
      const auto &attr = set->GetDescriptor();
      require(attr.GetNFields() == 5 && attr.GetFieldDescriptor(attr.FindFieldId("code", attr.FindFieldId("_userData")))
                 .GetTypeName() == "std::int32_t", "incorrect linked set schema");
      std::cout << ",\"attribute_link\":{\"name\":\"quality\",\"version\":\"1.0\",\"anchor_offset\":"
                << locator.GetPosition<U64>() << ",\"anchor_stored_bytes\":" << locator.GetNBytesOnStorage()
                << ",\"dataset\":";
      inventory(attr, bytes, end);
      std::cout << '}';
   }
   std::cout << "}\n";
}

U64 proc(const char *path, std::string_view key)
{
   std::ifstream file(path);
   for (std::string line; std::getline(file, line);) {
      if (line.starts_with(key))
         return std::stoull(line.substr(key.size()));
   }
   throw std::runtime_error("missing Linux process metric");
}

U64 nanos(Clock::time_point start)
{
   return std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - start).count();
}

void emit(const Reduction &sum, U64 elapsed, std::optional<U64> finish, U64 readBefore, U64 writeBefore)
{
   const auto read = proc("/proc/self/io", "read_bytes:") - readBefore;
   const auto written = proc("/proc/self/io", "write_bytes:") - writeBefore;
   std::cout << "{\"elapsed_ns\":" << elapsed << ",\"rss_kib\":" << proc("/proc/self/status", "VmHWM:")
             << ",\"storage_read_bytes\":" << read << ",\"storage_written_bytes\":" << written
             << ",\"source_requested_bytes\":null,\"source_fetched_bytes\":null,\"accounted_peak_bytes\":null"
             << ",\"finish_ns\":" << (finish ? std::to_string(*finish) : "null") << ",\"reduction\":";
   sum.json();
   std::cout << "}\n";
}

void measure(std::string_view mode, Family family, const char *path, U64 batch, const char *destination)
{
   const auto read = proc("/proc/self/io", "read_bytes:");
   const auto written = proc("/proc/self/io", "write_bytes:");
   const auto start = Clock::now();
   if (mode.starts_with("rdf-")) {
      require(family == Family::Native, "unexpected RDataFrame workload");
      auto frame = ROOT::RDF::FromRNTuple("events", path);
      require(frame.GetNSlots() == 1, "unexpected RDataFrame worker count");
      Reduction sum;
      if (destination) {
         ROOT::RDF::RSnapshotOptions options;
         options.fMode = "NEW";
         options.fOutputFormat = ROOT::RDF::ESnapshotOutputFormat::kRNTuple;
         options.fCompressionAlgorithm = ROOT::RCompressionSetting::EAlgorithm::kZLIB;
         options.fCompressionLevel = 4;
         options.fVector2RVec = false;
         options.fInitialUnzippedPageSize = 1024;
         options.fMaxUnzippedPageSize = 1024;
         options.fEnableSamePageMerging = false;
         // RDataFrame reads the vector as RVec. Snapshot needs the storage type.
         frame.Redefine("hits", [&](const RDFHits &hits, ULong64_t row, std::int32_t id) {
            addNative(sum, row, id, &hits);
            return Hits(hits.begin(), hits.end());
         }, {"hits", "rdfentry_", "id"}).Snapshot("events", destination, {"id", "hits"}, options);
         syncFile(destination);
      } else if (mode == "rdf-full") {
         frame.Foreach([&](ULong64_t row, std::int32_t id, const RDFHits &hits) {
            addNative(sum, row, id, &hits);
         }, {"rdfentry_", "id", "hits"});
      } else {
         frame.Foreach([&](ULong64_t row, std::int32_t id) { addNative<Hits>(sum, row, id, nullptr); },
                       {"rdfentry_", "id"});
      }
      emit(sum, nanos(start), std::nullopt, read, written);
      return;
   }
   auto input = open(path);
   std::unique_ptr<Output> out;
   if (destination)
      out = std::make_unique<Output>(destination, family, batch);
   const auto sum = consume(*input, family, mode == "project", out.get(), false);
   std::optional<U64> finish;
   if (out) {
      const auto sealing = Clock::now();
      out->finish();
      syncFile(destination);
      finish = nanos(sealing);
   }
   emit(sum, nanos(start), finish, read, written);
}
} // namespace

int main(int argc, char **argv)
{
   try {
      require(argc >= 5, "missing mode, family, path, or entry/batch count");
      const std::string_view mode = argv[1];
      const auto family = familyNamed(argv[2]);
      const U64 parameter = std::stoull(argv[4]);
      require(parameter > 0, "zero entry/batch count");
      if (mode == "generate") {
         require(argc == 6, "missing generator batch");
         generate(family, argv[3], parameter, std::stoull(argv[5]));
      } else if (mode == "verify") {
         require(argc == 5, "unexpected verification arguments");
         verify(family, argv[3], parameter);
      } else {
         require((argc == 6 && (mode == "write" || mode == "rdf-write")) ||
                 (argc == 5 && (mode == "full" || mode == "project" || mode == "rdf-full" || mode == "rdf-project")),
                 "invalid measurement mode");
         measure(mode, family, argv[3], parameter, argc == 6 ? argv[5] : nullptr);
      }
   } catch (const std::exception &error) {
      std::cerr << error.what() << '\n';
      return 1;
   }
}
