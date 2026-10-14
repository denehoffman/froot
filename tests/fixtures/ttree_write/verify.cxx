#include <TFile.h>
#include <TTree.h>
#include <TBranch.h>
#include <TBasket.h>
#include <TLeaf.h>
#include <TKey.h>
#include <TList.h>
#include <TStreamerInfo.h>
#include <TFree.h>
#include <TROOT.h>
#include <limits>
#include <stdexcept>
#include <string>
#include <vector>

int main(int argc,char **argv) {
    if((argc!=3 && argc!=5) || std::string(gROOT->GetVersion())!="6.40.04") throw std::runtime_error("ROOT 6.40.04 required");
    const char *tree_name=argc==5?argv[3]:"events", *field_name=argc==5?argv[4]:"value.I";
    const auto count=std::stoll(argv[2]);
    TFile file(argv[1],"READ");
    if(file.IsZombie() || file.TestBit(TFile::kRecovered) || file.GetEND()!=file.GetSize()) throw std::runtime_error("invalid finalized file bookkeeping");
    auto infos=file.GetStreamerInfoList();
    if(!infos || infos->GetSize()<10) throw std::runtime_error("missing class metadata");
    for(auto expected: {std::pair{"TTree",20}, {"TBranch",13}, {"TLeaf",2}, {"TLeafI",1}, {"TNamed",1}, {"TObject",1}}) {
        auto info=dynamic_cast<TStreamerInfo *>(infos->FindObject(expected.first));
        if(!info || info->GetClassVersion()!=expected.second || info->GetElements()->GetEntries()==0)
            throw std::runtime_error("class declaration differs");
    }
    if(file.GetListOfKeys()->GetSize()!=1 || !file.GetKey(tree_name)) throw std::runtime_error("directory key list differs");
    auto tree=file.Get<TTree>(tree_name);
    if(!tree || tree->GetEntries()!=count || tree->GetListOfBranches()->GetEntries()!=1) throw std::runtime_error("tree shape differs");
    auto branch=tree->GetBranch(field_name);
    if(!branch || branch->GetEntries()!=count || branch->GetListOfLeaves()->GetEntries()!=1) throw std::runtime_error("branch metadata differs");
    auto leaf=static_cast<TLeaf *>(branch->GetListOfLeaves()->At(0));
    if(std::string(leaf->ClassName())!="TLeafI" || leaf->GetLenStatic()!=1 || leaf->GetLeafCount()) throw std::runtime_error("leaf schema differs");
    const std::vector<int> values={0,-1,1,std::numeric_limits<int>::min(),std::numeric_limits<int>::max(),42,-42,100,-100,7,8,9,10,11,12,13,14,15,16};
    int value=0;tree->SetBranchAddress(field_name,&value);
    for(long long i=0;i<count;++i) if(tree->GetEntry(i)<=0 || value!=values[i%values.size()]) throw std::runtime_error("value differs");
    long long total=0;
    if(branch->GetBasketEntry()[0]!=0 || branch->GetBasketEntry()[branch->GetWriteBasket()]!=count) throw std::runtime_error("entry index differs");
    for(int i=0;i<branch->GetWriteBasket();++i) {
        auto basket=branch->GetBasket(i);
        auto entries=branch->GetBasketEntry()[i+1]-branch->GetBasketEntry()[i];
        if(!basket || entries<=0 || basket->GetVersion()!=1004 || basket->GetNevBufSize()!=4 || basket->GetNevBuf()!=entries ||
           basket->GetNbytes()!=branch->GetBasketBytes()[i] || basket->GetSeekKey()!=branch->GetBasketSeek(i) ||
           basket->GetNbytes()!=basket->GetKeylen()+entries*4) throw std::runtime_error("basket metadata differs");
        total+=basket->GetNbytes();
    }
    if(branch->GetTotBytes()!=total || branch->GetZipBytes()!=total || tree->GetTotBytes()!=total || tree->GetZipBytes()!=total)
        throw std::runtime_error("tree byte counters differ");
    // READ mode does not allocate TFile's mutable free-list container. Use
    // ROOT's key/free parsers directly without opening UPDATE or modifying output.
    TKey free_key(file.GetSeekFree(),file.GetNbytesFree(),&file);
    free_key.ReadFile();
    char *free_buffer=free_key.GetBuffer();free_key.ReadKeyBuffer(free_buffer);
    free_buffer=free_key.GetBuffer();TFree tail;tail.ReadBuffer(free_buffer);
    char free_count[4];
    if(file.ReadBuffer(free_count,24,4) || std::string(free_count,4)!=std::string("\0\0\0\1",4) || tail.GetFirst()!=file.GetEND() || tail.GetLast()<=file.GetEND())
        throw std::runtime_error("free-tail bookkeeping differs");
    tree->ResetBranchAddresses();
}
