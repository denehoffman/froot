#include <ROOT/RColumn.hxx>
#include <ROOT/RField.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleSerialize.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <ROOT/RPageStorage.hxx>
#include <TBufferFile.h>
#include <TClonesArray.h>
#include <TFile.h>
#include <TLorentzVector.h>
#include <TStreamerInfo.h>
#include <TVector3.h>

#include <cstdint>
#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

namespace {
constexpr int entries = 9;
constexpr int extents[] = {0, 3, 4, 8, 4, 5, 2, 6, 0};
constexpr unsigned masks[] = {0, 7, 5, 5, 10, 0, 3, 1, 0};
constexpr unsigned persisted = ~unsigned(TObject::kIsOnHeap | TObject::kNotDeleted);

struct Array : public TClonesArray {
   explicit Array(const char *type) : TClonesArray(type, 12) {}
   void SetLowerBound(int lower) { fLowerBound = lower; }
};

void check(bool valid, const char *message)
{
   if (!valid)
      throw std::runtime_error(message);
}

void fill(Array &array, bool lorentz, int entry)
{
   array.SetLowerBound(0);
   array.Clear("C");
   array.BypassStreamer(false);
   array.SetName(entry % 2 ? "sparse-\xff-name" : "dense-even");
   array.SetUniqueID(70 + entry);
   array.SetBit(1u << 9);
   for (int i = 0; i < extents[entry]; ++i) {
      if ((masks[entry] & (1u << i)) == 0)
         continue;
      const double x = entry * 100 + i + .25;
      TObject *value;
      if (lorentz) {
         TVector3 momentum(x, -x, x + .5);
         momentum.SetUniqueID(2000 * entry + i + 1);
         momentum.SetBit(1u << 21, (entry + i) % 2 == 0);
         value = new (array[i]) TLorentzVector(momentum, x + 10.);
      } else {
         value = new (array[i]) TVector3(x, -x, x + .5);
      }
      value->SetUniqueID(1000 * entry + i);
      value->SetBit(1u << 20, (entry + i) % 2 != 0);
   }
   array.SetLast(extents[entry] - 1);
   array.SetLowerBound(entry % 2 ? -3 : 2);
}

void verify_slots(const TClonesArray &array, bool lorentz, int entry)
{
   const int lower = entry % 2 ? -3 : 2;
   check(array.GetClass() && array.GetClass()->GetClassVersion() == (lorentz ? 4 : 3),
         "bad contained class version");
   check(std::string(array.GetClass()->GetName()) == (lorentz ? "TLorentzVector" : "TVector3"),
         "bad contained class name");
   check(array.GetEntriesFast() == extents[entry] && array.LowerBound() == lower && !array.CanBypassStreamer(),
         "bad serialized slots or collection layout");
   check(array.GetUniqueID() == unsigned(70 + entry) && array.TestBits(persisted) == (1u << 9),
         "bad collection base");
   check(std::string(array.GetName()) == (entry % 2 ? "sparse-\xff-name" : "dense-even"), "bad name");
   for (int i = 0; i < extents[entry]; ++i) {
      const auto *value = array.At(i + lower);
      const bool present = (masks[entry] & (1u << i)) != 0;
      check(bool(value) == present, "bad slot validity");
      if (!present)
         continue;
      check(value->GetUniqueID() == unsigned(1000 * entry + i) &&
            value->TestBits(persisted) == ((entry + i) % 2 ? 1u << 20 : 0), "bad slot base");
      const double x = entry * 100 + i + .25;
      if (lorentz) {
         auto p = dynamic_cast<const TLorentzVector *>(value);
         check(p && p->Px() == x && p->Py() == -x && p->Pz() == x + .5 && p->E() == x + 10., "bad Lorentz vector");
         const auto momentum = p->Vect();
         check(momentum.GetUniqueID() == unsigned(2000 * entry + i + 1) &&
               momentum.TestBits(persisted) == ((entry + i) % 2 == 0 ? 1u << 21 : 0),
               "bad embedded momentum base");
      } else {
         auto p = dynamic_cast<const TVector3 *>(value);
         check(p && p->X() == x && p->Y() == -x && p->Z() == x + .5, "bad three-vector");
      }
   }
}

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=clones.root").c_str(), "RECREATE");
   check(!file.IsZombie(), "could not create fixture");
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto row = model->MakeField<std::int32_t>("row");
   model->AddField(std::make_unique<ROOT::RStreamerField>("p4s", "TClonesArray"));
   model->AddField(std::make_unique<ROOT::RStreamerField>("v3s", "TClonesArray"));
   auto p4s = std::make_shared<Array>("TLorentzVector");
   auto v3s = std::make_shared<Array>("TVector3");
   model->GetDefaultEntry().BindValue<TClonesArray>("p4s", p4s);
   model->GetDefaultEntry().BindValue<TClonesArray>("v3s", v3s);
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(24);
   options.SetMaxUnzippedPageSize(24);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (int i = 0; i < entries; ++i) {
      *row = i;
      fill(*p4s, true, i);
      fill(*v3s, false, i);
      writer->Fill();
      if (i == 2 || i == 5)
         writer->CommitCluster(true);
   }
}

void verify(const char *path, const std::string &mode)
{
   auto source = ROOT::Internal::RPageSource::Create("events", path);
   source->Attach();
   auto descriptor = source->GetSharedDescriptorGuard()->Clone();
   check(descriptor.GetNEntries() == entries, "bad entry count");
   bool sawClones = false, sawLorentz = false, sawVector = false;
   for (const auto &extra : descriptor.GetExtraTypeInfoIterable()) {
      const auto infos = ROOT::Internal::RNTupleSerializer::DeserializeStreamerInfos(extra.GetContent()).Unwrap();
      for (const auto &[number, info] : infos) {
         const std::string name = info->GetName();
         if (name == "TClonesArray")
            sawClones |= info->GetClassVersion() == 4 && info->GetCheckSum() == 0xb6c0ca63;
         else if (name == "TLorentzVector")
            sawLorentz |= info->GetClassVersion() == 4 && info->GetCheckSum() == 0xe3dec1a1;
         else if (name == "TVector3")
            sawVector |= info->GetClassVersion() == 3 && info->GetCheckSum() == 0xabb6be1e;
      }
   }
   const bool produced = mode != "written-p4" && mode != "written-v3";
   const bool verifyP4 = mode != "written-v3";
   const bool verifyV3 = mode != "written-p4";
   check(sawLorentz == verifyP4 && sawVector && sawClones == !produced, "bad encountered or declared dictionary");
   std::cout << "outer-streamer-info " << sawClones << '\n';
   for (bool lorentz : {true, false}) {
      if ((lorentz && !verifyP4) || (!lorentz && !verifyV3))
         continue;
      const auto *name = lorentz ? "p4s" : "v3s";
      auto id = descriptor.FindFieldId(name);
      const auto &field = descriptor.GetFieldDescriptor(id);
      check(field.GetStructure() == ROOT::ENTupleStructure::kStreamer &&
            field.GetTypeName() == "TClonesArray" && field.GetTypeVersion() == 4 &&
            field.GetTypeChecksum() == 0xb6c0ca63, "bad field declaration");
      auto indexType = descriptor.GetColumnDescriptor(descriptor.FindPhysicalColumnId(id, 0, 0)).GetType();
      auto byteType = descriptor.GetColumnDescriptor(descriptor.FindPhysicalColumnId(id, 1, 0)).GetType();
      check(byteType == ROOT::ENTupleColumnType::kByte, "bad Byte lane");
      auto index = ROOT::Internal::RColumn::Create<ROOT::Internal::RColumnIndex>(indexType, 0, 0);
      auto payload = ROOT::Internal::RColumn::Create<std::byte>(byteType, 1, 0);
      index->ConnectPageSource(id, *source);
      payload->ConnectPageSource(id, *source);
      unsigned crossed = 0;
      for (int i = 0; i < entries; ++i) {
         ROOT::RNTupleLocalIndex start;
         ROOT::NTupleSize_t bytes, available;
         index->GetCollectionInfo(i, &start, &bytes);
         payload->MapV<std::byte>(start, available);
         crossed += available < bytes;
         std::vector<std::byte> body(bytes);
         payload->ReadV(start, bytes, body.data());
         const auto *raw = reinterpret_cast<const unsigned char *>(body.data());
         check(bytes >= 6 && raw[4] == 0 && raw[5] == 4, "bad direct class-body version");
         TClonesArray array;
         TBufferFile buffer(TBuffer::kRead, bytes, body.data(), false);
         array.Streamer(buffer);
         check(buffer.Length() == static_cast<int>(bytes), "array did not consume the bounded body");
         verify_slots(array, lorentz, i);
      }
      check(crossed != 0, "no cross-page values");
      std::cout << "field " << name << " 4 cross-page " << crossed << '\n';
   }
   auto reader = ROOT::RNTupleReader::Open("events", path);
   auto row = reader->GetView<std::int32_t>("row");
   for (int i = 0; i < entries; ++i) {
      check(row(i) == i, "bad native row");
      auto entry = reader->CreateEntry();
      reader->LoadEntry(i, *entry);
      if (verifyP4)
         verify_slots(*entry->GetPtr<TClonesArray>("p4s"), true, i);
      if (verifyV3)
         verify_slots(*entry->GetPtr<TClonesArray>("v3s"), false, i);
   }
}
} // namespace

int main(int argc, char **argv)
{
   if (argc != 3)
      return 2;
   const std::string mode = argv[1];
   if (mode == "generate")
      generate(argv[2]);
   else if (mode != "producer" && mode != "written-p4" && mode != "written-v3")
      return 2;
   verify(argv[2], mode);
}
