#include <ROOT/RMiniFile.hxx>
#include <ROOT/RNTuple.hxx>
#include <ROOT/RNTupleAttrReading.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RRawFile.hxx>
#include <TFile.h>
#include <TKey.h>

#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <string>
#include <vector>

namespace {
void check(bool ok, const char *context)
{
   if (!ok)
      throw std::runtime_error(context);
}

void verify(const char *path)
{
   TFile file(path, "READ");
   check(!file.IsZombie() && !file.TestBit(TFile::kRecovered), "incomplete ROOT file");
   check(file.GetListOfKeys()->GetSize() == 1, "attribute sets leaked into the ordinary keys");
   const auto *key = file.GetKey("events");
   check(key && std::string(key->GetClassName()) == "ROOT::RNTuple", "incorrect ordinary key");
   const auto *anchor = file.Get<ROOT::RNTuple>("events");
   check(anchor && anchor->GetSeekFooter() < static_cast<std::uint64_t>(key->GetSeekKey()),
         "owner anchor precedes its footer");
   auto reader = ROOT::RNTupleReader::Open("events", path);
   check(reader->GetNEntries() == 8, "incorrect number of owner entries");
   auto event = reader->GetView<std::int32_t>("event");
   for (int i = 0; i < 8; ++i)
      check(event(i) == i, "incorrect event value");
   std::cout << "owner " << reader->GetNEntries() << " footer " << anchor->GetSeekFooter()
             << " key " << key->GetSeekKey() << '\n';

   auto raw = ROOT::Internal::RRawFile::Create(path);
   ROOT::Internal::RMiniFileReader mini(raw.get());
   const auto &owner = reader->GetDescriptor();
   constexpr const char *names[] = {"calibration", "range_only", "caf\xc3\xa9"};
   constexpr unsigned counts[] = {3, 1, 0};
   constexpr std::uint64_t starts[] = {3, 1, 2};
   constexpr std::uint64_t lengths[] = {0, 4, 2};
   const std::vector<std::int32_t> hits[] = {{}, {5, -5}, {14}};
   constexpr const char *labels[] = {"old EOF", "retrospective", "overlap"};
   check(owner.GetNAttributeSets() == 3, "incorrect number of attribute links");
   unsigned index = 0;
   for (const auto &link : owner.GetAttrSetIterable()) {
      const auto &name = link.GetName();
      check(name == names[index], "incorrect stored link name or order");
      check(link.GetSchemaVersionMajor() == 1 && link.GetSchemaVersionMinor() == 0, "incorrect schema version");
      check(!file.GetKey(name.c_str()), "linked set has a directory key");
      const auto &locator = link.GetAnchorLocator();
      const auto location = locator.GetPosition<std::uint64_t>();
      const auto stored = locator.GetNBytesOnStorage();
      check(location + stored <= anchor->GetSeekFooter(), "attribute anchor follows the owner footer");
      auto linked = mini.GetNTupleProperAtOffset(location, stored, link.GetAnchorLength()).Unwrap();
      check(linked.GetSeekHeader() < linked.GetSeekFooter() &&
            linked.GetSeekFooter() + linked.GetNBytesFooter() <= location, "attribute footer follows its anchor");
      auto set = reader->OpenAttributeSet(name);
      auto entry = set->CreateEntry();
      const auto count = counts[index];
      check(set->GetNEntries() == count, "incorrect attribute row count");
      std::cout << "set " << name << ' ' << count << " footer " << linked.GetSeekFooter()
                << " anchor " << location << '\n';
      if (index == 0) {
         auto code = entry->GetPtr<std::int32_t>("code");
         auto label = entry->GetPtr<std::string>("label");
         auto values = entry->GetPtr<std::vector<std::int32_t>>("hits");
         for (unsigned row = 0; row < count; ++row) {
            const auto range = set->LoadEntry(row, *entry);
            check(range.GetStart() == starts[row] && range.GetLength() == lengths[row], "incorrect original range");
            check(*code == 10 + static_cast<int>(row) * 10 && *label == labels[row] && *values == hits[row],
                  "incorrect native attribute values");
            std::cout << "row " << row << ' ' << range.GetStart() << ' ' << range.GetLength()
                      << ' ' << *code << ' ' << *label << " hits";
            for (auto value : *values)
               std::cout << ' ' << value;
            std::cout << '\n';
         }
      } else if (index == 1) {
         const auto range = set->LoadEntry(0, *entry);
         check(range.GetStart() == 0 && range.GetLength() == 3, "incorrect range-only row");
         std::cout << "range-only row 0 0 3\n";
      }
      ++index;
   }
}
} // namespace

int main(int argc, char **argv)
{
   if (argc != 2)
      return 2;
   verify(argv[1]);
}
