#include <ROOT/RColumn.hxx>
#include <ROOT/RField.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleSerialize.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <ROOT/RPageStorage.hxx>
#include <TBufferFile.h>
#include <TFile.h>
#include <TLorentzVector.h>
#include <TStreamerInfo.h>
#include <TVector3.h>

#include <algorithm>
#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

namespace {
constexpr unsigned entries = 13;
constexpr unsigned storedBit = BIT(20);
constexpr unsigned persistedMask = ~unsigned(TObject::kIsOnHeap | TObject::kNotDeleted);

void check(bool ok, const char *message)
{
   if (!ok)
      throw std::runtime_error(message);
}

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=streamed.root").c_str(), "RECREATE");
   check(!file.IsZombie(), "could not create fixture");
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto id = model->MakeField<std::int32_t>("id");
   model->AddField(std::make_unique<ROOT::RStreamerField>("p4", "TLorentzVector"));
   model->AddField(std::make_unique<ROOT::RStreamerField>("v3", "TVector3"));
   auto p4 = model->GetDefaultEntry().GetPtr<TLorentzVector>("p4");
   auto v3 = model->GetDefaultEntry().GetPtr<TVector3>("v3");
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(24);
   options.SetMaxUnzippedPageSize(24);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (unsigned i = 0; i < entries; ++i) {
      *id = i;
      TVector3 momentum(i + .125, -2. * i - .25, 3. * i + .5);
      momentum.SetUniqueID(200 + i);
      momentum.SetBit(storedBit, i % 3 == 1);
      std::destroy_at(p4.get());
      std::construct_at(p4.get(), momentum, 10. * i + .75);
      p4->SetUniqueID(100 + i);
      p4->SetBit(storedBit, i % 2 == 0);
      v3->SetXYZ(-double(i) - .5, i + .25, -3. * i - .125);
      v3->SetUniqueID(300 + i);
      v3->SetBit(storedBit, i % 2 != 0);
      writer->Fill();
      if (i == 3 || i == 8)
         writer->CommitCluster(true);
   }
}

void verify_value(const TLorentzVector &value, double i)
{
   check(value.Px() == i + .125 && value.Py() == -2. * i - .25 &&
         value.Pz() == 3. * i + .5 && value.E() == 10. * i + .75, "bad TLorentzVector");
   const auto row = static_cast<unsigned>(i);
   check(value.GetUniqueID() == 100 + row && value.TestBits(persistedMask) == (row % 2 == 0 ? storedBit : 0),
         "bad TLorentzVector TObject base");
   const auto momentum = value.Vect();
   check(momentum.GetUniqueID() == 200 + row && momentum.TestBits(persistedMask) == (row % 3 == 1 ? storedBit : 0),
         "bad embedded TVector3 TObject base");
}

void verify_value(const TVector3 &value, double i)
{
   check(value.X() == -i - .5 && value.Y() == i + .25 &&
         value.Z() == -3. * i - .125, "bad TVector3");
   const auto row = static_cast<unsigned>(i);
   check(value.GetUniqueID() == 300 + row && value.TestBits(persistedMask) == (row % 2 != 0 ? storedBit : 0),
         "bad TVector3 TObject base");
}

template <class Value>
void verify_field(ROOT::Internal::RPageSource &source, const ROOT::RNTupleDescriptor &descriptor,
                  const char *name, const char *className, unsigned version,
                  unsigned checksum, std::size_t bytesPerValue)
{
   auto id = descriptor.FindFieldId(name);
   const auto &field = descriptor.GetFieldDescriptor(id);
   check(field.GetStructure() == ROOT::ENTupleStructure::kStreamer &&
         field.GetTypeName() == className && field.GetTypeVersion() == version &&
         field.GetTypeChecksum() == checksum, "bad streamed field declaration");
   std::cout << "field " << name << ' ' << className << ' ' << version << ' ' << checksum << '\n';
   auto indexId = descriptor.FindPhysicalColumnId(id, 0, 0);
   auto payloadId = descriptor.FindPhysicalColumnId(id, 1, 0);
   auto indexType = descriptor.GetColumnDescriptor(indexId).GetType();
   auto byteType = descriptor.GetColumnDescriptor(payloadId).GetType();
   check(byteType == ROOT::ENTupleColumnType::kByte, "streamed payload is not a Byte column");
   auto index = ROOT::Internal::RColumn::Create<ROOT::Internal::RColumnIndex>(indexType, 0, 0);
   auto payload = ROOT::Internal::RColumn::Create<std::byte>(byteType, 1, 0);
   index->ConnectPageSource(id, source);
   payload->ConnectPageSource(id, source);
   unsigned crossPage = 0;
   for (unsigned i = 0; i < entries; ++i) {
      ROOT::RNTupleLocalIndex start;
      ROOT::NTupleSize_t length, available;
      index->GetCollectionInfo(i, &start, &length);
      check(length == bytesPerValue, "bad class-body interval length");
      payload->MapV<std::byte>(start, available);
      crossPage += available < length;
      std::vector<std::byte> bytes(length);
      payload->ReadV(start, length, bytes.data());
      TBufferFile buffer(TBuffer::kRead, length, bytes.data(), false);
      Value value;
      value.Streamer(buffer);
      check(buffer.Length() == static_cast<int>(length), "bad class-body framing");
      verify_value(value, i);
   }
   check(crossPage != 0, "no cross-page class-body intervals");
   std::cout << "cross-page " << name << ' ' << crossPage << '\n';
}

void verify(const char *path)
{
   auto source = ROOT::Internal::RPageSource::Create("events", path);
   source->Attach();
   source->RegisterStreamerInfos();
   auto descriptor = source->GetSharedDescriptorGuard()->Clone();
   check(descriptor.GetNEntries() == entries, "bad entry count");
   for (const auto &extra : descriptor.GetExtraTypeInfoIterable()) {
      auto infos = ROOT::Internal::RNTupleSerializer::DeserializeStreamerInfos(extra.GetContent()).Unwrap();
      std::vector<std::string> classes;
      for (const auto &pair : infos) {
         const auto *info = pair.second;
         classes.emplace_back(std::string(info->GetName()) + " " + std::to_string(info->GetClassVersion()) +
                              " " + std::to_string(info->GetCheckSum()));
      }
      std::sort(classes.begin(), classes.end());
      for (const auto &entry : classes)
         std::cout << "info " << entry << '\n';
   }
   verify_field<TLorentzVector>(*source, descriptor, "p4", "TLorentzVector", 4, 3823026593u, 64);
   verify_field<TVector3>(*source, descriptor, "v3", "TVector3", 3, 2880880158u, 40);
   auto reader = ROOT::RNTupleReader::Open("events", path);
   auto id = reader->GetView<std::int32_t>("id");
   for (unsigned i = 0; i < entries; ++i) {
      check(id(i) == static_cast<int>(i), "bad native row");
      reader->LoadEntry(i);
      const auto &entry = reader->GetModel().GetDefaultEntry();
      verify_value(*entry.GetPtr<TLorentzVector>("p4"), i);
      verify_value(*entry.GetPtr<TVector3>("v3"), i);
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
   else if (mode != "verify")
      return 2;
   verify(argv[2]);
}
