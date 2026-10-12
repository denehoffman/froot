#include <TFile.h>
#include <TTree.h>
#include <TBranch.h>
#include <TKey.h>
#include <TBasket.h>
#include <TSystem.h>
#include <TROOT.h>
#include <iostream>
#include <stdexcept>
#include <vector>
void froot_finish_readback(const char* path="/tmp/froot-finish-layout-check.root",Long64_t expected=3){
 try {
  TFile f(path,"READ");
  if(f.IsZombie()||f.TestBit(TFile::kRecovered)) throw std::runtime_error("file zombie or recovered");
  auto t=f.Get<TTree>("events");
  if(!t||t->GetEntries()!=expected)throw std::runtime_error("tree entry count");
  double x;int y;t->SetBranchAddress("x",&x);t->SetBranchAddress("y",&y);
  for(Long64_t i=0;i<expected;i++)if(t->GetEntry(i)<=0||x!=i+.5||y!=i+10)throw std::runtime_error("value mismatch");
  Long64_t total=0;
  for(auto name:{"x","y"}) {
   auto b=t->GetBranch(name);
   if(b->GetEntries()!=expected||b->GetBasketEntry()[0]!=0||b->GetBasketEntry()[b->GetWriteBasket()]!=expected)throw std::runtime_error("branch entries/boundaries");
   Long64_t branchTotal=0;
   for(int i=0;i<b->GetWriteBasket();i++){
    auto k=b->GetBasket(i);
    if(!k||k->GetSeekKey()!=b->GetBasketSeek(i)||k->GetNbytes()!=b->GetBasketBytes()[i]||k->GetNbytes()!=k->GetKeylen()+k->GetObjlen())throw std::runtime_error("basket metadata");
    if(b->GetBasketEntry()[i]+k->GetNevBuf()!=b->GetBasketEntry()[i+1])throw std::runtime_error("basket event range");
    branchTotal+=k->GetNbytes();
    std::cout<<name<<" basket="<<i<<" seek="<<k->GetSeekKey()<<" bytes="<<k->GetNbytes()<<" entries="<<k->GetNevBuf()<<" first="<<b->GetBasketEntry()[i]<<"\n";
   }
   if(b->GetTotBytes()!=branchTotal||b->GetZipBytes()!=branchTotal)throw std::runtime_error("branch byte counts");
   total+=branchTotal;
  }
  if(t->GetTotBytes()!=total||t->GetZipBytes()!=total)throw std::runtime_error("tree byte counts");
  if(f.GetEND()!=f.GetSize())throw std::runtime_error("EOF");
  std::cout<<"READBACK_OK ROOT="<<gROOT->GetVersion()<<" entries="<<expected<<" tree_bytes="<<total<<" END="<<f.GetEND()<<" SIZE="<<f.GetSize()<<"\n";
 }catch(const std::exception& e){std::cerr<<"READBACK_FAILED "<<e.what()<<"\n";gSystem->Exit(1);}
}
