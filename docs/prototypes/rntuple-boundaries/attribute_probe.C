// Throwaway ROOT oracle: native attribute wrappers and persisted row identity.
#include <ROOT/RNTupleWriter.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleAttrWriting.hxx>
#include <ROOT/RNTupleAttrReading.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <TFile.h>
#include <TKey.h>
#include <TROOT.h>
#include <TSystem.h>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>

void attribute_probe(const char *output_dir = "/tmp") {
  try {
    if (std::string(gROOT->GetVersion()) != "6.40.04")
      throw std::runtime_error("This prototype requires project-shell ROOT 6.40.04");
    const std::string directory(output_dir);
    const auto path = directory + "/PROTOTYPE-attributes.root";
    {
      TFile file(path.c_str(), "RECREATE");
      if (file.IsZombie()) throw std::runtime_error("Cannot create output");
      auto model = ROOT::RNTupleModel::Create();
      auto event = model->MakeField<std::uint64_t>("event");
      auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file);
      auto calibration = ROOT::RNTupleModel::Create();
      auto code = calibration->MakeField<std::int32_t>("code");
      auto label = calibration->MakeField<std::string>("label");
      auto cal = writer->CreateAttributeSet(std::move(calibration), "calibration");
      auto monitor = ROOT::RNTupleModel::Create();
      auto monCode = monitor->MakeField<std::int32_t>("code");
      auto monLabel = monitor->MakeField<std::string>("label");
      auto mon = writer->CreateAttributeSet(std::move(monitor), "monitor");
      auto emptyZero = cal->BeginRange();
      *code = 10; *label = "empty_zero";
      cal->CommitRange(std::move(emptyZero)); // calibration row 0
      auto monitorZero = mon->BeginRange();
      *monCode = 100; *monLabel = "monitor_empty";
      mon->CommitRange(std::move(monitorZero));
      auto wide = cal->BeginRange();
      auto monitorAll = mon->BeginRange();
      auto fillUntil = [&](std::uint64_t end) {
        while (*event < end) { writer->Fill(); ++*event; }
      };
      fillUntil(3);
      auto inner = cal->BeginRange();
      auto sameStart = cal->BeginRange();
      fillUntil(6);
      *code = 11; *label = "inner"; cal->CommitRange(std::move(inner)); // row 1
      *code = 12; *label = "wide"; cal->CommitRange(std::move(wide)); // row 2, earlier start
      *code = 13; *label = "same_start"; cal->CommitRange(std::move(sameStart)); // row 3
      auto tail = cal->BeginRange();
      fillUntil(12);
      *code = 14; *label = "tail"; cal->CommitRange(std::move(tail)); // row 4
      auto emptyEof = cal->BeginRange();
      *code = 15; *label = "empty_eof"; cal->CommitRange(std::move(emptyEof)); // row 5
      *monCode = 101; *monLabel = "monitor_all";
      mon->CommitRange(std::move(monitorAll));
      writer.reset(); // Attribute anchors finish before the main footer/anchor.
      file.Close();
    }
    std::ofstream out(directory + "/attributes.tsv");
    if (!out) throw std::runtime_error("Cannot create TSV");
    auto reader = ROOT::RNTupleReader::Open("events", path);
    out << "OWNER\t" << reader->GetNEntries() << '\n';
    auto ids = [&](const char *kind, const std::string &set,
                   std::uint64_t start, std::uint64_t length,
                   ROOT::Experimental::RNTupleAttrEntryIterable iterable) {
      out << "QUERY\t" << set << '\t' << kind << '\t' << start << '\t' << length << '\t';
      bool first = true;
      for (auto id : iterable) { if (!first) out << ','; first = false; out << id; }
      if (first) out << '-';
      out << '\n';
    };
    for (const auto &set : reader->GetDescriptor().GetAttrSetIterable()) {
      const auto &name = set.GetName();
      out << "SET\t" << name << '\t' << set.GetSchemaVersionMajor() << '\t'
          << set.GetSchemaVersionMinor() << '\n';
      auto attr = reader->OpenAttributeSet(name);
      const auto &desc = attr->GetDescriptor();
      auto fields = [&](auto &&self, ROOT::DescriptorId_t parent) -> void {
        for (const auto &field : desc.GetFieldIterable(parent)) {
          out << "FIELD\t" << name << '\t' << field.GetId() << '\t' << field.GetParentId()
              << '\t' << field.GetFieldName() << '\t' << field.GetTypeName() << '\n';
          self(self, field.GetId());
        }
      };
      fields(fields, desc.GetFieldZeroId());
      auto entry = attr->CreateEntry();
      auto c = entry->GetPtr<std::int32_t>("code");
      auto text = entry->GetPtr<std::string>("label");
      // Direct persisted row enumeration preserves commit order, including empty ranges.
      for (std::size_t id = 0; id < attr->GetNEntries(); ++id) {
        auto range = attr->LoadEntry(id, *entry);
        out << "ATTR\t" << name << '\t' << id << '\t' << range.GetStart() << '\t'
            << range.GetLength() << '\t' << *c << '\t' << *text << '\n';
      }
      out << "ALL\t" << name << '\t';
      bool first = true;
      for (auto id : attr->GetAttributes()) { if (!first) out << ','; first = false; out << id; }
      if (first) out << '-';
      out << '\n';
      for (std::uint64_t index : {0u, 2u, 3u, 5u, 6u, 11u, 12u})
        ids("cover", name, index, 0, attr->GetAttributes(index));
      for (auto query : {std::pair<std::uint64_t,std::uint64_t>{0,0}, {0,12}, {2,7},
                         {3,6}, {6,12}, {12,12}}) {
        ids("contains", name, query.first, query.second-query.first,
            attr->GetAttributesContainingRange(query.first, query.second));
        ids("inside", name, query.first, query.second-query.first,
            attr->GetAttributesInRange(query.first, query.second));
      }
    }
    {
      TFile file(path.c_str(), "READ");
      if (file.IsZombie() || file.TestBit(TFile::kRecovered))
        throw std::runtime_error("Finalized file did not reopen normally");
      TIter next(file.GetListOfKeys());
      while (auto *key = static_cast<TKey *>(next()))
        out << "KEY\t" << key->GetName() << '\t' << key->GetClassName() << '\n';
      if (file.Get("calibration") || file.Get("monitor"))
        throw std::runtime_error("Attribute anchor unexpectedly appeared as ordinary key");
    }
    out.close();
    if (!out) throw std::runtime_error("TSV write failed");
    std::cout << "ATTRIBUTE_PROBE_OK ROOT=" << gROOT->GetVersion()
              << " owner_entries=12 sets=2 attr_rows=8 exported=" << directory << "/attributes.tsv\n";
  } catch (const std::exception &e) {
    std::cerr << "ATTRIBUTE_PROBE_FAILED " << e.what() << '\n';
    gSystem->Exit(1);
  }
}
