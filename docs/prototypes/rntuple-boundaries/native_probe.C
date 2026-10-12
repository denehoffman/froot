// THROWAWAY ROOT oracle. No froot reader/writer or production format decoder.
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RPageStorage.hxx>
#include <ROOT/RColumn.hxx>
#include <ROOT/RColumnElementBase.hxx>
#include <TROOT.h>
#include <TSystem.h>
#include <fstream>
#include <iostream>
#include <iomanip>
#include <optional>
#include <variant>
#include <vector>
#include <functional>
#include <stdexcept>

namespace froot_native_probe_detail {
using Id = ROOT::DescriptorId_t;
using Local = ROOT::RNTupleLocalIndex;
using Column = ROOT::Internal::RColumn;
using ColumnIndex = ROOT::Internal::RColumnIndex;
using ColumnSwitch = ROOT::Internal::RColumnSwitch;

std::vector<std::vector<double>> Nested(unsigned e) {
  switch(e % 4) {
    case 0: return {};
    case 1: return {{}, {e + .25, e + .5}};
    case 2: return {{e + .25}, {}, {e + .5, e + .75, e + 1.}};
    default: return {{}, {}, {}};
  }
}

template<class T, class Emit>
void DumpColumn(ROOT::Internal::RPageSource &source,
                const ROOT::RNTupleDescriptor &desc,
                const ROOT::RColumnDescriptor &cd,
                std::ostream &out, const char *record, Emit emit) {
  auto column = Column::Create<T>(cd.GetType(), cd.GetIndex(), cd.GetRepresentationIndex());
  column->ConnectPageSource(cd.GetFieldId(), source);
  for(const auto &cluster : desc.GetClusterIterable()) {
    const auto &range = cluster.GetColumnRange(cd.GetPhysicalId());
    if(range.IsSuppressed()) throw std::runtime_error("unexpected suppressed native column");
    for(std::uint64_t i=0; i<range.GetNElements(); ++i) {
      T value{};
      column->Read(Local(cluster.GetId(), i), &value);
      out << record << '\t' << cd.GetFieldId() << '\t' << cluster.GetId() << '\t' << i;
      emit(out, value);
      out << '\n';
    }
  }
}
}

void native_probe(const char *output_dir="/tmp") {
  using namespace froot_native_probe_detail;
  try {
    if(std::string(gROOT->GetVersion()) != "6.40.04") throw std::runtime_error("requires pinned ROOT 6.40.04");
    const std::string rootpath=std::string(output_dir)+"/PROTOTYPE-native.root";
    const std::string exportpath=std::string(output_dir)+"/native.tsv";
    {
      auto model=ROOT::RNTupleModel::Create();
      auto nested=model->MakeField<std::vector<std::vector<double>>>("nested");
      auto opt=model->MakeField<std::optional<int>>("maybe");
      auto active=model->MakeField<std::variant<int,double>>("choice");
      ROOT::RNTupleWriteOptions options;
      options.SetCompression(0);
      options.SetInitialUnzippedPageSize(32);
      options.SetMaxUnzippedPageSize(64);
      auto writer=ROOT::RNTupleWriter::Recreate(std::move(model),"native",rootpath,options);
      std::shared_ptr<std::variant<int,double>> late;
      for(unsigned e=0; e<12; ++e) {
        if(e==4) {
          writer->CommitCluster(true);
          auto updater=writer->CreateModelUpdater();
          updater->BeginUpdate();
          late=updater->MakeField<std::variant<int,double>>("lateChoice");
          updater->CommitUpdate();
        }
        if(e==7) writer->CommitCluster();
        *nested=Nested(e);
        *opt=(e%3==0) ? std::nullopt : std::optional<int>(100+e);
        if(e%2==0) *active=static_cast<int>(200+e); else *active=e+.125;
        if(late) {
          if(e%2==0) *late=static_cast<int>(300+e); else *late=e+.875;
        }
        writer->Fill();
      }
    }
    auto reader=ROOT::RNTupleReader::Open("native",rootpath);
    if(reader->GetNEntries()!=12) throw std::runtime_error("wrong native entry count");
    auto source=ROOT::Internal::RPageSource::Create("native",rootpath);
    source->Attach();
    auto desc=source->GetSharedDescriptorGuard()->Clone();
    std::ofstream out(exportpath);
    if(!out) throw std::runtime_error("cannot create native export");
    out << std::setprecision(17) << "FORMAT\tfroot-native-boundary-v1\nROOT\t" << gROOT->GetVersion() << '\n';
    std::function<void(Id)> dumpFields=[&](Id id) {
      const auto &field=desc.GetFieldDescriptor(id);
      out << "FIELD\t" << field.GetId() << '\t' << field.GetParentId() << '\t'
          << field.GetFieldName() << '\t' << field.GetTypeName() << '\t'
          << static_cast<unsigned>(field.GetStructure()) << '\n';
      for(auto child:field.GetLinkIds()) dumpFields(child);
    };
    dumpFields(desc.GetFieldZeroId());
    for(const auto &cd:desc.GetColumnIterable()) {
      out << "COLUMN\t" << cd.GetPhysicalId() << '\t' << cd.GetFieldId() << '\t'
          << ROOT::Internal::RColumnElementBase::GetColumnTypeName(cd.GetType()) << '\t'
          << cd.GetRepresentationIndex() << '\t' << cd.GetFirstElementIndex() << '\n';
    }
    for(const auto &cluster:desc.GetClusterIterable()) {
      out << "CLUSTER\t" << cluster.GetId() << '\t' << cluster.GetFirstEntryIndex() << '\t' << cluster.GetNEntries() << '\n';
      for(const auto &cd:desc.GetColumnIterable()) {
        const auto &range=cluster.GetColumnRange(cd.GetPhysicalId());
        out << "RANGE\t" << cd.GetPhysicalId() << '\t' << cluster.GetId() << '\t'
            << range.GetFirstElementIndex() << '\t' << range.GetNElements() << '\t' << range.IsSuppressed() << '\n';
        std::uint64_t localFirst=0;
        for(const auto &page:cluster.GetPageRange(cd.GetPhysicalId()).GetPageInfos()) {
          out << "PAGE\t" << cd.GetPhysicalId() << '\t' << cluster.GetId() << '\t'
              << localFirst << '\t' << page.GetNElements() << '\t'
              << static_cast<unsigned>(page.GetLocator().GetType()) << '\t';
          if(page.GetLocator().GetType()==ROOT::RNTupleLocator::kTypePageZero) out << '-';
          else out << page.GetLocator().GetPosition<std::uint64_t>();
          out << '\t' << page.GetLocator().GetNBytesOnStorage() << '\t' << page.HasChecksum() << '\n';
          localFirst+=page.GetNElements();
        }
      }
    }
    for(const auto &cd:desc.GetColumnIterable()) {
      using CT=ROOT::ENTupleColumnType;
      switch(cd.GetType()) {
        case CT::kIndex64: case CT::kIndex32: case CT::kSplitIndex64: case CT::kSplitIndex32:
          DumpColumn<ColumnIndex>(*source,desc,cd,out,"INDEX",[](std::ostream &s,const auto &v){s << '\t' << static_cast<std::uint64_t>(v);}); break;
        case CT::kSwitch:
          DumpColumn<ColumnSwitch>(*source,desc,cd,out,"SWITCH",[](std::ostream &s,const auto &v){s << '\t' << v.GetTag() << '\t' << v.GetIndex();}); break;
        case CT::kInt32: case CT::kSplitInt32:
          DumpColumn<std::int32_t>(*source,desc,cd,out,"SCALAR",[](std::ostream &s,const auto &v){s << '\t' << v;}); break;
        case CT::kReal64: case CT::kSplitReal64:
          DumpColumn<double>(*source,desc,cd,out,"SCALAR",[](std::ostream &s,const auto &v){s << '\t' << v;}); break;
        default: throw std::runtime_error("unexpected native column type");
      }
    }
    auto nestedView=reader->GetView<std::vector<std::vector<double>>>("nested");
    auto optView=reader->GetView<std::optional<int>>("maybe");
    auto activeView=reader->GetView<std::variant<int,double>>("choice");
    auto lateView=reader->GetView<std::variant<int,double>>("lateChoice");
    unsigned valueless=0, elements=0;
    for(const auto &cluster:desc.GetClusterIterable()) {
      for(std::uint64_t local=0; local<cluster.GetNEntries(); ++local) {
        auto e=cluster.GetFirstEntryIndex()+local;
        out << "EVENT\t" << e << '\t' << cluster.GetId() << '\t' << local << '\n';
        const auto &nested=nestedView(e);
        if(nested!=Nested(e)) throw std::runtime_error("native nested value mismatch");
        for(unsigned outer=0; outer<nested.size(); ++outer) {
          out << "OUTER\t" << e << '\t' << outer << '\t' << nested[outer].size() << '\n';
          for(unsigned inner=0; inner<nested[outer].size(); ++inner) {
            out << "ELEMENT\t" << e << '\t' << outer << '\t' << inner << '\t' << nested[outer][inner] << '\n';
            ++elements;
          }
        }
        const auto &opt=optView(e);
        if(opt.has_value()!=(e%3!=0) || (opt && *opt!=100+e)) throw std::runtime_error("native optional mismatch");
        out << "OPTIONAL\t" << e << '\t' << opt.has_value() << '\t';
        if(opt) out << *opt; else out << '-';
        out << '\n';
        for(auto fieldName:{"choice","lateChoice"}) {
          auto fid=desc.FindFieldId(fieldName);
          const auto &cd=desc.GetColumnDescriptor(desc.FindPhysicalColumnId(fid,0,0));
          auto column=Column::Create<ColumnSwitch>(cd.GetType(),0,0);
          column->ConnectPageSource(fid,*source);
          ColumnSwitch sw;
          column->Read(Local(cluster.GetId(),local),&sw);
          const auto &var=std::string(fieldName)=="choice" ? activeView(e) : lateView(e);
          if(sw.GetTag()==0 && (std::holds_alternative<int>(var) || std::holds_alternative<double>(var)))
            throw std::runtime_error("deferred variant unexpectedly has an active case");
          if(sw.GetTag()!=0 && var.index()!=sw.GetTag()-1) throw std::runtime_error("native active case mismatch");
          if(sw.GetTag()!=0) {
            auto integerBase=std::string(fieldName)=="choice" ? 200 : 300;
            auto fraction=std::string(fieldName)=="choice" ? .125 : .875;
            if((e%2==0 && (sw.GetTag()!=1 || std::get<int>(var)!=integerBase+e)) ||
               (e%2!=0 && (sw.GetTag()!=2 || std::get<double>(var)!=e+fraction)))
              throw std::runtime_error("native variant value mismatch");
          }
          out << "CPPVARIANT\t" << fieldName << '\t' << e << '\t' << var.index() << '\t' << var.valueless_by_exception() << '\n';
          if(sw.GetTag()==0) ++valueless;
          out << "VARIANT\t" << fieldName << '\t' << e << '\t' << sw.GetTag() << '\t' << sw.GetIndex() << '\t';
          if(sw.GetTag()==0) out << "-\t-";
          else if(sw.GetTag()==1) out << "0\t" << std::get<int>(var);
          else if(sw.GetTag()==2) out << "1\t" << std::get<double>(var);
          else throw std::runtime_error("unexpected native variant tag");
          out << '\n';
        }
      }
    }
    if(valueless!=4 || elements!=18) throw std::runtime_error("unexpected native corpus counts");
    out.flush();
    if(!out) throw std::runtime_error("native export write failed");
    std::cout << "NATIVE_OK ROOT=" << gROOT->GetVersion() << " entries=12 clusters=" << desc.GetNActiveClusters()
              << " elements=" << elements << " deferred_valueless=" << valueless << " export=" << exportpath << '\n';
  } catch(const std::exception &e) {
    std::cerr << "NATIVE_FAILED " << e.what() << '\n';
    gSystem->Exit(1);
  }
}
