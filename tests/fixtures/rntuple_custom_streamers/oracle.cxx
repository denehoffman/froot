#include "../custom_streamers/ExternalRecord.h"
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
#include <TStreamerInfo.h>

#include <bit>
#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <string>
#include <vector>

namespace {
constexpr int entries = 7;
constexpr auto persistedMask = ~unsigned(TObject::kIsOnHeap | TObject::kNotDeleted);

void check(bool condition, const char *message)
{
   if (!condition)
      throw std::runtime_error(message);
}

void fill(ExternalRecord &value, int row)
{
   value.SetUniqueID(700 + row);
   value.SetBit(1u << 9);
   value.id = row * 13 - 37;
   value.energy = row == 3 ? -0.0 : row + 0.125;
   value.momentum.SetXYZ(row + 0.25, -row - 0.5, 100 + row);
   value.momentum.SetUniqueID(900 + row);
}

void compare(const ExternalRecord &value, int row)
{
   ExternalRecord expected;
   fill(expected, row);
   check(value.GetUniqueID() == expected.GetUniqueID() &&
         value.TestBits(persistedMask) == expected.TestBits(persistedMask), "base differs");
   check(value.id == expected.id && std::bit_cast<std::uint64_t>(value.energy) ==
         std::bit_cast<std::uint64_t>(expected.energy), "scalars differ");
   check(value.momentum == expected.momentum &&
         value.momentum.TestBits(persistedMask) == expected.momentum.TestBits(persistedMask) &&
         value.momentum.GetUniqueID() == expected.momentum.GetUniqueID(), "nested vector differs");
}

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=custom-streamed.root").c_str(), "RECREATE");
   check(!file.IsZombie(), "could not create ROOT fixture");
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto row = model->MakeField<std::int32_t>("row");
   model->AddField(std::make_unique<ROOT::RStreamerField>("record", "ExternalRecord"));
   auto value = model->GetDefaultEntry().GetPtr<ExternalRecord>("record");
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(24);
   options.SetMaxUnzippedPageSize(24);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (int i = 0; i < entries; ++i) {
      *row = i;
      fill(*value, i);
      writer->Fill();
      if (i == 2 || i == 4)
         writer->CommitCluster(true);
   }
}

void verify(const char *path)
{
   auto source = ROOT::Internal::RPageSource::Create("events", path);
   source->Attach();
   const auto descriptor = source->GetSharedDescriptorGuard()->Clone();
   const auto fieldID = descriptor.FindFieldId("record");
   const auto &field = descriptor.GetFieldDescriptor(fieldID);
   check(descriptor.GetNEntries() == entries && field.GetStructure() == ROOT::ENTupleStructure::kStreamer &&
         field.GetTypeName() == "ExternalRecord" && field.GetTypeVersion() == FROOT_RECORD_VERSION &&
         field.GetTypeChecksum() == ExternalRecord::Class()->GetCheckSum(), "bad outer declaration");
   std::cout << "field " << field.GetTypeName() << ' ' << field.GetTypeVersion() << ' '
             << *field.GetTypeChecksum() << '\n';
   bool ownInfo = false;
   bool childInfo = false;
   for (const auto &extra : descriptor.GetExtraTypeInfoIterable()) {
      auto classes = ROOT::Internal::RNTupleSerializer::DeserializeStreamerInfos(extra.GetContent()).Unwrap();
      for (const auto &[number, info] : classes) {
         const std::string name = info->GetName();
         if (name == "ExternalRecord")
            ownInfo |= info->GetClassVersion() == FROOT_RECORD_VERSION && info->GetCheckSum() == *field.GetTypeChecksum();
         else if (name == "TVector3")
            childInfo |= info->GetClassVersion() == 3 && info->GetCheckSum() == 0xabb6be1e;
      }
   }
   check(ownInfo && childInfo, "missing embedded class or child declaration");
   auto indexType = descriptor.GetColumnDescriptor(descriptor.FindPhysicalColumnId(fieldID, 0, 0)).GetType();
   auto byteType = descriptor.GetColumnDescriptor(descriptor.FindPhysicalColumnId(fieldID, 1, 0)).GetType();
   check(byteType == ROOT::ENTupleColumnType::kByte, "invalid streamed byte lane");
   auto index = ROOT::Internal::RColumn::Create<ROOT::Internal::RColumnIndex>(indexType, 0, 0);
   auto payload = ROOT::Internal::RColumn::Create<std::byte>(byteType, 1, 0);
   index->ConnectPageSource(fieldID, *source);
   payload->ConnectPageSource(fieldID, *source);
   for (int i = 0; i < entries; ++i) {
      ROOT::RNTupleLocalIndex start;
      ROOT::NTupleSize_t bytes, available;
      index->GetCollectionInfo(i, &start, &bytes);
      check(bytes == 68, "bad custom class-body extent");
      payload->MapV<std::byte>(start, available);
      check(available < bytes, "fixture interval does not cross a page");
      std::vector<std::byte> body(bytes);
      payload->ReadV(start, bytes, body.data());
      const auto *raw = reinterpret_cast<const unsigned char *>(body.data());
      check(raw[4] == 0 && raw[5] == FROOT_RECORD_VERSION, "bad direct class-body version");
      ExternalRecord value;
      TBufferFile buffer(TBuffer::kRead, bytes, body.data(), false);
      value.Streamer(buffer);
      check(buffer.Length() == static_cast<int>(bytes), "custom decoder did not consume its interval");
      compare(value, i);
   }
   auto reader = ROOT::RNTupleReader::Open("events", path);
   auto row = reader->GetView<std::int32_t>("row");
   for (int i = 0; i < entries; ++i) {
      check(row(i) == i, "native row differs");
      reader->LoadEntry(i);
      compare(*reader->GetModel().GetDefaultEntry().GetPtr<ExternalRecord>("record"), i);
   }
   std::cout << "cross-page " << entries << '\n';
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
