#include <ROOT/RNTupleAttrReading.hxx>
#include <ROOT/RNTupleAttrWriting.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TFile.h>
#include <TKey.h>

#include <algorithm>
#include <cstdint>
#include <iostream>
#include <optional>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

namespace {
void check(bool ok, const char *context)
{
   if (!ok)
      throw std::runtime_error(context);
}

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=attrs.root").c_str(), "RECREATE");
   check(!file.IsZombie(), "failed to create ROOT file");
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto event = model->MakeField<std::uint64_t>("event");
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(24);
   options.SetMaxUnzippedPageSize(32);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);

   auto monitor = ROOT::RNTupleModel::Create();
   auto monitorCode = monitor->MakeField<std::int32_t>("code");
   auto monitorLabel = monitor->MakeField<std::string>("label");
   auto mon = writer->CreateAttributeSet(std::move(monitor), "monitor");

   auto calibration = ROOT::RNTupleModel::Create();
   auto code = calibration->MakeField<std::int32_t>("code");
   auto label = calibration->MakeField<std::string>("label");
   auto hits = calibration->MakeField<std::vector<std::int32_t>>("hits");
   auto choice = calibration->MakeField<std::optional<double>>("quality");
   auto cal = writer->CreateAttributeSet(std::move(calibration), "calibration");

   auto spare = ROOT::RNTupleModel::Create();
   spare->MakeField<std::int32_t>("code");
   writer->CreateAttributeSet(std::move(spare), "caf\xc3\xa9");
   auto rangeOnly = writer->CreateAttributeSet(ROOT::RNTupleModel::Create(), "range_only");

   auto fillUntil = [&](std::uint64_t end) {
      while (*event < end) {
         writer->Fill();
         ++*event;
      }
   };
   auto store = [&](auto range, int row, const char *text) {
      *code = 10 + row;
      *label = text;
      *hits = row % 2 ? std::vector<std::int32_t>{row, -row} : std::vector<std::int32_t>{};
      *choice = row % 2 ? std::optional<double>(row + .5) : std::nullopt;
      cal->CommitRange(std::move(range));
   };

   store(cal->BeginRange(), 0, "empty_zero");
   *monitorCode = 100;
   *monitorLabel = "monitor_empty";
   mon->CommitRange(mon->BeginRange());

   auto wide = cal->BeginRange();
   auto monitorAll = mon->BeginRange();
   auto noValues = rangeOnly->BeginRange();
   fillUntil(3);
   rangeOnly->CommitRange(std::move(noValues));
   auto inner = cal->BeginRange();
   auto sameStart = cal->BeginRange();
   fillUntil(6);
   store(std::move(inner), 1, "inner");
   store(std::move(wide), 2, "wide");
   store(std::move(sameStart), 3, "same_start");

   auto tail = cal->BeginRange();
   fillUntil(12);
   store(std::move(tail), 4, "tail");
   store(cal->BeginRange(), 5, "empty_eof");
   *monitorCode = 101;
   *monitorLabel = "monitor_all";
   mon->CommitRange(std::move(monitorAll));
   writer.reset();

   auto controlModel = ROOT::RNTupleModel::Create();
   auto sample = controlModel->MakeField<std::uint64_t>("event");
   auto control = ROOT::RNTupleWriter::Append(std::move(controlModel), "control", file, options);
   for (*sample = 0; *sample < 12; ++*sample)
      control->Fill();
}

void verify(const char *path)
{
   TFile file(path, "READ");
   check(!file.IsZombie() && !file.TestBit(TFile::kRecovered), "failed to reopen file");
   check(file.GetListOfKeys()->GetSize() == 2, "incorrect ordinary key count");
   for (const auto *name : {"events", "control"}) {
      auto *key = file.GetKey(name);
      check(key && std::string(key->GetClassName()) == "ROOT::RNTuple", "incorrect ordinary key");
   }
   check(ROOT::RNTupleReader::Open("control", path)->GetNEntries() == 12, "incorrect control entry count");
   auto reader = ROOT::RNTupleReader::Open("events", path);
   check(reader->GetNEntries() == 12, "incorrect owner entry count");
   auto event = reader->GetView<std::uint64_t>("event");
   for (unsigned i = 0; i < 12; ++i)
      check(event(i) == i, "incorrect event value");
   check(reader->GetDescriptor().GetNAttributeSets() == 4, "incorrect number of linked sets");

   constexpr std::uint64_t starts[] = {0, 3, 0, 3, 6, 12};
   constexpr std::uint64_t lens[] = {0, 3, 6, 3, 6, 0};
   constexpr const char *labels[] = {"empty_zero", "inner", "wide", "same_start", "tail", "empty_eof"};
   for (const auto &set : reader->GetDescriptor().GetAttrSetIterable()) {
      const auto &name = set.GetName();
      check(set.GetSchemaVersionMajor() == 1 && set.GetSchemaVersionMinor() == 0, "incorrect attribute version");
      check(!file.Get(name.c_str()), "link has leaked into ordinary keys");
      auto attr = reader->OpenAttributeSet(name);
      auto entry = attr->CreateEntry();
      const auto &desc = attr->GetDescriptor();
      auto user = desc.FindFieldId("_userData");
      check(user != ROOT::kInvalidDescriptorId &&
            desc.GetFieldDescriptor(user).GetStructure() == ROOT::ENTupleStructure::kRecord,
            "incorrect stored wrapper");
      if (name == "range_only") {
         check(attr->GetNEntries() == 1, "incorrect range-only row count");
         const auto range = attr->LoadEntry(0, *entry);
         check(range.GetStart() == 0 && range.GetLength() == 3, "incorrect range-only range");
         std::cout << "set range_only 1.0 1\nrow range_only 0 0 3\n";
         continue;
      }
      auto code = entry->GetPtr<std::int32_t>("code");
      const bool calibration = name == "calibration";
      const bool monitor = name == "monitor";
      check(calibration || monitor || name == "caf\xc3\xa9", "incorrect set name");
      const auto count = calibration ? 6u : monitor ? 2u : 0u;
      check(attr->GetNEntries() == count, "incorrect attribute row count");
      std::cout << "set " << name << " 1.0 " << count << '\n';
      if (count == 0)
         continue;
      auto label = entry->GetPtr<std::string>("label");
      for (unsigned i = 0; i < count; ++i) {
         const auto range = attr->LoadEntry(i, *entry);
         check(range.GetStart() == (calibration ? starts[i] : 0) &&
               range.GetLength() == (calibration ? lens[i] : 12 * i), "incorrect stored range");
         check(*code == static_cast<int>(i + (calibration ? 10 : 100)), "incorrect attribute code");
         check(*label == (calibration ? labels[i] : i == 0 ? "monitor_empty" : "monitor_all"),
               "incorrect attribute label");
         if (calibration) {
            const auto hits = entry->GetPtr<std::vector<std::int32_t>>("hits");
            const auto quality = entry->GetPtr<std::optional<double>>("quality");
            const int value = i;
            check(*hits == (i % 2 ? std::vector<std::int32_t>{value, -value} : std::vector<std::int32_t>{}),
                  "incorrect vector");
            check(*quality == (i % 2 ? std::optional<double>(i + .5) : std::nullopt), "incorrect optional");
         }
         std::cout << "row " << name << ' ' << i << ' ' << range.GetStart() << ' ' << range.GetLength()
                   << ' ' << *code << ' ' << *label << '\n';
      }
   }
}

void verifyQueries(const char *path)
{
   auto owner = ROOT::RNTupleReader::Open("events", path);
   for (const auto *name : {"calibration", "monitor", "range_only"}) {
      auto set = owner->OpenAttributeSet(name);
      auto entry = set->CreateEntry();
      auto emit = [&](const char *relation, std::uint64_t start, std::uint64_t end, auto matches) {
         std::vector<std::uint64_t> ids;
         for (auto id : matches)
            ids.push_back(id);
         std::sort(ids.begin(), ids.end());
         std::cout << name << '\t' << relation << '\t' << start << '\t' << end;
         for (auto id : ids)
            std::cout << '\t' << id;
         std::cout << '\n';
      };
      for (std::uint64_t point : {0u, 3u, 6u, 11u, 12u})
         emit("cover", point, std::min(point + 1, owner->GetNEntries()), set->GetAttributes(point));
      for (const auto &[start, end] :
           {std::pair<std::uint64_t, std::uint64_t>{0, 0}, {0, 12}, {2, 7}, {3, 6}, {6, 12}, {12, 12}}) {
         emit("contains", start, end, set->GetAttributesContainingRange(start, end));
         emit("inside", start, end, set->GetAttributesInRange(start, end));
         // ROOT has no overlap query. Compute the intersection width from
         // each independently read persisted range.
         std::vector<std::uint64_t> overlaps;
         for (std::uint64_t id = 0; id < set->GetNEntries(); ++id) {
            const auto range = set->LoadEntry(id, *entry);
            const auto lower = std::max(start, range.GetStart());
            const auto upper = std::min(end, range.GetStart() + range.GetLength());
            if (upper > lower)
               overlaps.push_back(id);
         }
         emit("overlap", start, end, overlaps);
      }
   }
}
} // namespace

int main(int argc, char **argv)
{
   if (argc != 3)
      return 2;
   const std::string mode = argv[1];
   if (mode == "queries") {
      verifyQueries(argv[2]);
      return 0;
   }
   if (mode == "generate")
      generate(argv[2]);
   else if (mode != "verify")
      return 2;
   verify(argv[2]);
}
