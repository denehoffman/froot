// Throwaway ROOT 6.40.04 producer and stored-column oracle; not a froot engine.
#include <ROOT/RColumn.hxx>
#include <ROOT/RField.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleSerialize.hxx>
#include <ROOT/RPageStorage.hxx>
#include <TBufferFile.h>
#include <TClonesArray.h>
#include <TLorentzVector.h>
#include <TVector3.h>
#include <TStreamerInfo.h>
#include <TROOT.h>
#include <TSystem.h>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <vector>
#include <cstring>

namespace froot_stream_probe_detail {
void require(bool yes, const char *message) { if (!yes) throw std::runtime_error(message); }
const char *encoding(ROOT::ENTupleColumnType type) {
   switch (type) {
   case ROOT::ENTupleColumnType::kIndex64: return "Index64";
   case ROOT::ENTupleColumnType::kSplitIndex64: return "SplitIndex64";
   case ROOT::ENTupleColumnType::kByte: return "Byte";
   default: throw std::runtime_error("unexpected column type in fixed profile");
   }
}
void verify(void *object, const std::string &name, unsigned event, std::ostream &manifest, bool record = true) {
   if (name == "p4") {
      auto &p = *static_cast<TLorentzVector *>(object);
      require(p.Px() == 1.25 && p.Py() == -2.5 && p.Pz() == 3.75 && p.E() == 10.0, "p4 mismatch");
      if (record) manifest << "VALUE\tp4\t" << event << "\t1.25\t-2.5\t3.75\t10\n";
   } else if (name == "v3") {
      auto &p = *static_cast<TVector3 *>(object);
      require(p.X() == 5.25 && p.Y() == -6.5 && p.Z() == 7.75, "v3 mismatch");
      if (record) manifest << "VALUE\tv3\t" << event << "\t5.25\t-6.5\t7.75\n";
   } else {
      auto &array = *static_cast<TClonesArray *>(object);
      const bool sparse = name == "sparse";
      const int extent = sparse ? 4 : 2;
      require(array.GetEntriesFast() == extent, "clones extent mismatch");
      require(!array.CanBypassStreamer(), "clones objectwise flag mismatch");
      for (int slot = 0; slot < extent; ++slot) {
         bool expected = !sparse || slot == 0 || slot == 3;
         require((array.At(slot) != nullptr) == expected, "clones hole mismatch");
         if (expected) {
            auto *p = dynamic_cast<TLorentzVector *>(array.At(slot));
            require(p && p->Px() == slot + 1.25 && p->Py() == -2.5 && p->Pz() == 3.75 && p->E() == 10.0,
                    "clones element mismatch");
         }
      }
      if (record) manifest << "CLONES\t" << name << '\t' << event << '\t' << extent << '\t'
                           << (sparse ? "0,3" : "0,1") << "\t4\tobjectwise\n";
   }
}
}

void stream_probe(const char *output_dir = "/tmp") {
   using namespace froot_stream_probe_detail;
   try {
      require(std::string(gROOT->GetVersion()) == "6.40.04", "pinned ROOT version required");
      std::string dir(output_dir);
      std::string path = dir + "/PROTOTYPE-stream.root";
      const char *names[] = {"p4", "v3", "dense", "sparse"};
      const char *classes[] = {"TLorentzVector", "TVector3", "TClonesArray", "TClonesArray"};
      {
         auto model = ROOT::RNTupleModel::Create();
         for (unsigned i = 0; i < 4; ++i)
            model->AddField(std::make_unique<ROOT::RStreamerField>(names[i], classes[i]));
         auto p4 = model->GetDefaultEntry().GetPtr<TLorentzVector>("p4");
         auto v3 = model->GetDefaultEntry().GetPtr<TVector3>("v3");
         auto dense = model->GetDefaultEntry().GetPtr<TClonesArray>("dense");
         auto sparse = model->GetDefaultEntry().GetPtr<TClonesArray>("sparse");
         p4->SetPxPyPzE(1.25, -2.5, 3.75, 10.0);
         v3->SetXYZ(5.25, -6.5, 7.75);
         dense->SetClass("TLorentzVector"); sparse->SetClass("TLorentzVector");
         dense->BypassStreamer(false); sparse->BypassStreamer(false);
         new ((*dense)[0]) TLorentzVector(1.25, -2.5, 3.75, 10.0);
         new ((*dense)[1]) TLorentzVector(2.25, -2.5, 3.75, 10.0);
         new ((*sparse)[0]) TLorentzVector(1.25, -2.5, 3.75, 10.0);
         new ((*sparse)[3]) TLorentzVector(4.25, -2.5, 3.75, 10.0);
         ROOT::RNTupleWriteOptions options;
         options.SetCompression(0);
         options.SetInitialUnzippedPageSize(64);
         options.SetMaxUnzippedPageSize(128);
         auto writer = ROOT::RNTupleWriter::Recreate(std::move(model), "streamed", path, options);
         writer->Fill(); writer->Fill(); writer->CommitCluster();
         writer->Fill(); writer->Fill(); writer->CommitDataset();
      }
      auto source = ROOT::Internal::RPageSource::Create("streamed", path);
      source->Attach(); source->RegisterStreamerInfos();
      require(source->GetNEntries() == 4, "entry count mismatch");
      std::ofstream manifest(dir + "/stream.tsv");
      std::ofstream binary(dir + "/stream-payloads.bin", std::ios::binary);
      manifest << "ORIGIN\tROOT\t6.40.04\tactual-unpacked-stored-byte-columns\n";
      {
         auto descriptor = source->GetSharedDescriptorGuard();
         unsigned extraIndex = 0;
         for (const auto &extra : descriptor->GetExtraTypeInfoIterable()) {
            std::string extraName = "PROTOTYPE-stream-info-" + std::to_string(extraIndex++) + ".bin";
            std::ofstream extraFile(dir + "/" + extraName, std::ios::binary);
            extraFile.write(extra.GetContent().data(), extra.GetContent().size());
            manifest << "EXTRA\t" << extraName << '\t' << static_cast<unsigned>(extra.GetContentId()) << '\t'
                     << extra.GetTypeName() << '\t' << extra.GetTypeVersion() << '\t' << extra.GetContent().size() << '\n';
            auto infos = ROOT::Internal::RNTupleSerializer::DeserializeStreamerInfos(extra.GetContent()).Unwrap();
            for (const auto &pair : infos) {
               manifest << "INFO\t" << pair.second->GetName() << '\t' << pair.second->GetClassVersion()
                        << '\t' << pair.second->GetCheckSum() << '\n';
            }
         }
      }
      std::uint64_t outputOffset = 0;
      for (unsigned f = 0; f < 4; ++f) {
         ROOT::DescriptorId_t fieldId;
         ROOT::ENTupleColumnType indexEncoding, bytesEncoding;
         {
            auto descriptor = source->GetSharedDescriptorGuard();
            fieldId = descriptor->FindFieldId(names[f]);
            const auto &field = descriptor->GetFieldDescriptor(fieldId);
            require(field.GetStructure() == ROOT::ENTupleStructure::kStreamer, "field role mismatch");
            manifest << "SOURCEFIELD\t" << field.GetId() << '\t' << field.GetParentId() << '\t'
                     << names[f] << '\t' << field.GetTypeName() << "\tstreamer\n";
            unsigned count = 0;
            for (const auto &column : descriptor->GetColumnIterable(fieldId)) {
               require(column.GetRepresentationIndex() == 0, "unexpected alternate representation");
               if (column.GetIndex() == 0) indexEncoding = column.GetType();
               else if (column.GetIndex() == 1) bytesEncoding = column.GetType();
               else throw std::runtime_error("unexpected column index");
               manifest << "COLUMN\t" << column.GetPhysicalId() << '\t' << column.GetFieldId() << '\t'
                        << column.GetIndex() << '\t' << encoding(column.GetType()) << '\n';
               ++count;
            }
            require(count == 2, "streamer field must have two columns");
            manifest << "FIELD\t" << names[f] << '\t' << field.GetTypeName() << '\t' << field.GetTypeVersion()
                     << '\t' << field.GetTypeChecksum().value_or(0) << '\t' << encoding(indexEncoding)
                     << '\t' << encoding(bytesEncoding) << '\n';
         }
         auto index = ROOT::Internal::RColumn::Create<ROOT::Internal::RColumnIndex>(indexEncoding, 0, 0);
         auto bytes = ROOT::Internal::RColumn::Create<std::byte>(bytesEncoding, 1, 0);
         index->ConnectPageSource(fieldId, *source); bytes->ConnectPageSource(fieldId, *source);
         std::vector<std::byte> first;
         for (unsigned event = 0; event < 4; ++event) {
            ROOT::RNTupleLocalIndex start;
            ROOT::NTupleSize_t length;
            index->GetCollectionInfo(event, &start, &length);
            std::vector<std::byte> payload(length);
            bytes->ReadV(start, length, payload.data());
            require(length >= 6, "class body too short");
            auto *raw = reinterpret_cast<const unsigned char *>(payload.data());
            unsigned bodyVersion = (unsigned(raw[4]) << 8) | raw[5];
            require(bodyVersion == (f == 1 ? 3 : 4), "class-body version mismatch");
            if (event == 0) first = payload;
            else require(first == payload, "repeat values differ across fresh contexts");
            binary.write(reinterpret_cast<const char *>(payload.data()), length);
            manifest << "INTERVAL\t" << names[f] << '\t' << event << '\t' << start.GetClusterId()
                     << '\t' << start.GetIndexInCluster() << '\t' << start.GetIndexInCluster() + length
                     << '\t' << outputOffset << '\t' << length << '\t' << f * 4 + event << '\n';
            manifest << "BODY\t" << names[f] << '\t' << event << '\t' << bodyVersion << "\tknown-class-body\n";
            ROOT::NTupleSize_t fragmentOffset = 0;
            unsigned fragmentCount = 0;
            while (fragmentOffset < length) {
               auto local = ROOT::RNTupleLocalIndex(start.GetClusterId(), start.GetIndexInCluster() + fragmentOffset);
               ROOT::NTupleSize_t available;
               bytes->MapV<std::byte>(local, available);
               auto fragmentLength = std::min(available, length - fragmentOffset);
               require(fragmentLength > 0, "empty mapped page fragment");
               manifest << "PAGE_PART\t" << names[f] << '\t' << event << '\t' << local.GetClusterId()
                        << '\t' << local.GetIndexInCluster() << '\t' << local.GetIndexInCluster() + fragmentLength
                        << '\n';
               fragmentOffset += fragmentLength;
               ++fragmentCount;
            }
            if (f >= 2) require(fragmentCount >= 2, "clone interval did not cross stored pages");
            outputOffset += length;
            TClass *cl = TClass::GetClass(classes[f]);
            void *object = cl->New();
            TBufferFile buffer(TBuffer::kRead, length, payload.data(), false);
            cl->Streamer(object, buffer);
            require(static_cast<unsigned>(buffer.Length()) == length, "bounded class body not fully consumed");
            verify(object, names[f], event, manifest);
            cl->Destructor(object);
         }
      }
      {
         auto descriptor = source->GetSharedDescriptorGuard();
         for (const auto &cluster : descriptor->GetClusterIterable())
            manifest << "CLUSTER\t" << cluster.GetId() << '\t' << cluster.GetFirstEntryIndex() << '\t'
                     << cluster.GetNEntries() << '\n';
      }
      auto reader = ROOT::RNTupleReader::Open("streamed", path);
      for (unsigned event = 0; event < 4; ++event) {
         reader->LoadEntry(event);
         auto &entry = reader->GetModel().GetDefaultEntry();
         verify(entry.GetPtr<TLorentzVector>("p4").get(), "p4", event, manifest, false);
         verify(entry.GetPtr<TVector3>("v3").get(), "v3", event, manifest, false);
         verify(entry.GetPtr<TClonesArray>("dense").get(), "dense", event, manifest, false);
         verify(entry.GetPtr<TClonesArray>("sparse").get(), "sparse", event, manifest, false);
      }
      require(manifest.good() && binary.good(), "export failed");
      std::cout << "STREAM_BOUNDARY_OK ROOT=" << gROOT->GetVersion()
                << " fields=4 entries=4 stored_intervals=16 bytes=" << outputOffset << '\n';
   } catch (const std::exception &error) {
      std::cerr << "STREAM_BOUNDARY_FAILED " << error.what() << '\n';
      gSystem->Exit(1);
   }
}
