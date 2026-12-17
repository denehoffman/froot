// Produce a small object of each class, then read both files with C++ ROOT.
#include <TArrayC.h>
#include <TArrayS.h>
#include <TArrayI.h>
#include <TArrayL.h>
#include <TArrayL64.h>
#include <TArrayF.h>
#include <TArrayD.h>
#include <TBits.h>
#include <TVectorD.h>
#include <TVectorF.h>
#include <TAttMarker.h>
#include <TFile.h>
#include <RooRealVar.h>
#include <RooArgList.h>
#include <RooFitResult.h>
#include <RooUniformBinning.h>
#include <TKey.h>
#include <TROOT.h>
#include <TDatime.h>
#include <TTime.h>
#include <TUUID.h>
#include <TVector2.h>
#include <TLorentzVector.h>
#include <TMatrixD.h>
#include <TMatrixF.h>
#include <TMatrixDSym.h>
#include <TMatrixFSym.h>
#include <TText.h>
#include <TLatex.h>
#include <TBox.h>
#include <TAttCanvas.h>
#include <TAttPad.h>
#include <TAtt3D.h>
#include <TAttAxis.h>
#include <TFeldmanCousins.h>
#include <TFriendElement.h>
#include <TBufferFile.h>
#include <TObjString.h>
#include <THashList.h>
#include <TMap.h>
#include <TList.h>
#include <TClonesArray.h>
#include <TEfficiency.h>
#include <TH1D.h>
#include <TMultiGraph.h>
#include <TGraphMultiErrors.h>
#include <TGraphErrors.h>
#include <TConfidenceLevel.h>
#include <TScatter.h>
#include <TF1.h>
#include <TF1Convolution.h>
#include <TF1NormSum.h>
#include <TLimitDataSource.h>
#include <TLimit.h>
#include <TPaveStats.h>
#include <TCanvas.h>
#include <TExec.h>
#include <algorithm>
#include <fstream>
#include <TProcessID.h>
#include <TProcessUUID.h>
#include <THashTable.h>
#include <TH2Poly.h>
#include <TRef.h>
#include <TRefArray.h>
#include <TRefTable.h>
#include <TTreeIndex.h>
#include <TBranchRef.h>
#include <TChain.h>
#include <TNtuple.h>
#include <TNtupleD.h>
#include <iostream>
#include <stdexcept>

void check(bool ok, const char* message) {
    if (!ok) throw std::runtime_error(message);
}

template<class A> void array(TFile& out) {
    A a(3);
    a[0] = -17;
    a[1] = 2;
    a[2] = 100;
    out.WriteObject(&a, A::Class()->GetName());
}

template<class M, class S, class V> void matrix(TFile& out) {
    M m(-2,-1,4,6);
    for (int i=-2;i<=-1;i++) for (int j=4;j<=6;j++) m(i,j)=10*i+j;
    out.WriteObject(&m,M::Class()->GetName());
    S sym(1,3);
    for (int i=1;i<=3;i++) for(int j=i;j<=3;j++) sym(i,j)=sym(j,i)=10*i+j;
    out.WriteObject(&sym,S::Class()->GetName());
    V v(-2,0);
    v[-2] = -0.; v[-1] = -2.5; v[0] = 40;
    out.WriteObject(&v,V::Class()->GetName());
}

template<class T> void store(TFile& out, const T& value) {
    out.WriteObject(&value, T::Class()->GetName());
}

void produce(const char* path) {
    TFile file(path, "RECREATE", "", 0);
    array<TArrayC>(file); array<TArrayS>(file); array<TArrayI>(file);
    array<TArrayL>(file); array<TArrayL64>(file); array<TArrayF>(file); array<TArrayD>(file);
    TArrayL64 wide(1); wide[0]=9007199254740993LL;
    file.WriteObject(&wide,"wide");
    store(file,TString(std::string("a\0b",3)));
    store(file,TDatime(2024,4,17,12,34,56));
    store(file,TTime(-9007199254740993LL));
    store(file,TUUID("01020304-0506-0708-090a-0b0c0d0e0f10"));
    TObject obj;
    obj.SetUniqueID(111); obj.SetBit(1u<<9);
    store(file,obj);
    TBits bits(19);
    for(unsigned i:{0,7,8,18}) bits.SetBitNumber(i);
    store(file,bits);
    store(file,TVector2(-1.25,2.5));
    store(file,TVector3(1.,2.,3.));
    store(file,TLorentzVector(4.,5.,6.,7.));
    matrix<TMatrixD,TMatrixDSym,TVectorD>(file);
    matrix<TMatrixF,TMatrixFSym,TVectorF>(file);
    store(file,TAttLine(6,2,3));
    store(file,TAttFill(9,1001));
    store(file,TAttMarker(2,5,1.25));
    store(file,TAttAxis()); store(file,TAttPad()); store(file,TAttCanvas());
    store(file,TAttText()); store(file,TAtt3D());
    store(file,TBox(-1.,2.,3.,4.));
    store(file,TFeldmanCousins(0.975));
    store(file,TFriendElement());
    store(file,TText(3.,5.,"point"));
    store(file,TLatex(-1.,7.,"#alpha"));
    TClonesArray strings("TObjString",3);
    strings.SetName("names");
    new(strings[0]) TObjString("first");
    new(strings[1]) TObjString("");
    (new(strings[2]) TObjString("last"))->SetUniqueID(42);
    strings.BypassStreamer(false);
    file.WriteObject(&strings,"clones");
    strings.BypassStreamer(true);
    file.WriteObject(&strings,"columns");
    TClonesArray momenta("TLorentzVector",3);
    momenta.BypassStreamer(false);
    new(momenta[0]) TLorentzVector(1.,2.,3.,4.);
    new(momenta[2]) TLorentzVector(2.,3.,4.,5.);
    file.WriteObject(&momenta,"momenta");
    TObjString a("entry A"), b("entry B");
    TList list; list.SetName("ordered"); list.Add(&a,"first"); list.Add(&b); list.Add(&a,"again");
    store(file,list);
    THashList hash; hash.Add(&b); hash.Add(&a);
    store(file,hash);
    TObjArray sparse(4,-2); sparse.AddAt(&a,-2); sparse.AddAt(&b,1);
    store(file,sparse);
    TMap map; map.Add(&a,&b);
    store(file,map);
    double x[]={1,2,3}, y[]={2,5,4}, ex[]={0.2,0.3,0.4}, ey[]={0.6,0.4,0.5};
    TMultiGraph mg("run","runs");
    mg.Add(new TGraph(3,x,y),"LP");
    mg.Add(new TGraphErrors(3,x,y,ex,ey),"P");
    store(file, mg);
    TGraphMultiErrors errors(3,x,y,ex,ey,ey,ex);
    errors.AddYError(3,ex,ey);
    store(file,errors);
    store(file,TScatter(3,x,y,ex,ey));
    TEfficiency efficiency("acceptance", "selection", 3, 0.,3.);
    efficiency.SetStatisticOption(TEfficiency::kBBayesian);
    efficiency.SetBetaBinParameters(1,2.5,3.5);
    efficiency.Fill(true,0.5); efficiency.Fill(false,0.5);
    efficiency.Fill(true,1.5);
    store(file,efficiency);
    TConfidenceLevel confidence(3);
    confidence.SetDtot(10); confidence.SetStot(0.5); confidence.SetBtot(2.);
    confidence.SetTSD(4.);
    confidence.SetTSB(new double[3]{3.,1.,2.});
    confidence.SetTSS(new double[3]{5.,4.,6.});
    confidence.SetLRS(new double[3]{7.,8.,9.});
    confidence.SetLRB(new double[3]{11.,10.,12.});
    store(file,confidence);
    TH1D hist("test","test",3,0.,3.);
    hist.Fill(1.5);
    hist.GetListOfFunctions()->Add(new TBox(0.,0.,1.,1.),"same");
    file.WriteObject(&hist,"box-hist");
    hist.SetDirectory(nullptr);
    store(file,TLimit());
    store(file,TLimitDataSource());
    TF1 fit("poly","[a] + [b]*x",-2.,5.);
    fit.SetParameters(1.5,-0.75);
    store(file,fit);
    store(file,*fit.GetFormula());
    TF1Parameters params(2);
    params.SetParameter(0,0.75);
    params.SetParameter(1,2.75);
    store(file,params);
    TF1 first("f1","gaus",-2.,2.), second("f2","expo",-2.,2.);
    first.SetParameters(1.,0.,1.);
    second.SetParameters(-0.5,0.1);
    store(file,TF1Convolution(&first,&second,-2.,2.,false));
    store(file,TF1NormSum(&first,&second,1.,2.));
    TPaveText note(0.1,0.2,0.4,0.7,"NDC");
    note.AddText("message");
    store(file,note);
    TPaveStats stats(0.1,0.3,0.4,0.6,"NDC");
    stats.AddText("N = 1");
    store(file,stats);
    TCanvas c("run_display","data",600,400);
    auto pad=new TPad("inset","region",0.1,0.1,0.8,0.8);
    pad->Draw();
    pad->cd();
    auto graph=new TGraph(3,x,y);
    graph->Draw("AL");
    store(file,*pad);
    store(file,c);
    store(file,TExec("inactive",""));
    TTree index_tree("source","source");
    index_tree.SetDirectory(nullptr);
    int run, entry;
    index_tree.Branch("run",&run);
    index_tree.Branch("entry",&entry);
    for (int i=0;i<4;++i) { run=1-i%2; entry=3-i; index_tree.Fill(); }
    index_tree.BuildIndex("run","entry");
    store(file,*static_cast<TTreeIndex*>(index_tree.GetTreeIndex()));
    TChain chain("events");
    chain.AddFile("one.root",12);
    chain.AddFile("two.root",7);
    chain.SetBranchStatus("run",false);
    std::fill(chain.GetTreeOffset()+chain.GetNtrees()+1,
              chain.GetTreeOffset()+chain.GetTreeOffsetLen(),0);
    store(file,chain);
    store(file,TBranchRef());
    store(file,TRefTable());
    store(file,TRef());
    store(file,TRefArray());
    TProcessUUID uuids;
    uuids.AddUUID("01020304-0506-0708-090a-0b0c0d0e0f10");
    store(file,uuids);
    TObjString value("lookup");
    THashTable table;
    table.Add(&value);
    store(file,table);
    TH2Poly polygons("detector","channels",2,0.,4.,2,0.,4.);
    polygons.SetDirectory(nullptr);
    polygons.AddBin(0.,0.,2.5,1.);
    polygons.AddBin(1.,2.,4.,4.);
    polygons.Fill(1.,0.5,2.5);
    polygons.Fill(3.,3.,4.0);
    polygons.Fill(-1.,-1.,1.25);
    store(file,polygons);
    store(file,*static_cast<TH2PolyBin*>(polygons.GetBins()->First()));
    RooRealVar mass("m","mass",1.25,0.,2.,"GeV");
    mass.setError(0.03);
    mass.setStringAttribute("data","sample");
    RooArgList parameters(mass);
    RooUniformBinning bins(-1.,1.,20,"angle");
    RooFitResult result("fit","one free parameter");
    result.setInitParList(parameters);
    result.setFinalParList(parameters);
    result.setMinNLL(4.25);
    result.setEDM(0.01);
    result.setNumInvalidNLL(1);
    result.setStatus(0);
    result.setCovQual(3);
    TMatrixDSym cor(1), cov(1);
    cor(0,0)=1.; cov(0,0)=0.0009;
    result.fillCorrMatrix({0.0},cor,cov);
    std::vector<std::pair<std::string,int>> history{{"MIGRAD",1},{"HESSE",0}};
    result.setStatusHistory(history);
    store(file,bins);
    store(file,mass);
    store(file,parameters);
    store(file,result);
    file.Close();
}

// Use independent processes for each file. ROOT records the global
// color palette on the first canvas written in a process.
void snapshot(const char *path, const char *folder) {
    TFile source(path);
    check(!source.IsZombie() && !source.TestBit(TFile::kRecovered) &&
          source.GetEND() == source.GetSize(), "file extent");
    int index=0;
    for(auto obj:*source.GetListOfKeys()) {
        auto key=static_cast<TKey*>(obj);
        auto cls=TClass::GetClass(key->GetClassName());
        check(cls!=nullptr, key->GetClassName());
        void *value=key->ReadObjectAny(cls);
        check(value!=nullptr,key->GetName());
        TBufferFile data(TBuffer::kWrite);
        data.WriteObjectAny(value,cls);
        std::ofstream output(std::string(folder)+"/"+std::to_string(index++), std::ios::binary);
        output << key->GetName() << '\n' << key->GetClassName() << '\n';
        output.write(data.Buffer(),data.Length());
        check(output.good(),key->GetName());
        cls->Destructor(value);
    }
}

int main(int argc,char **argv) {
    gROOT->SetBatch(true);
    check(std::string(gROOT->GetVersion())=="6.40.04","expected ROOT 6.40.04");
    if(argc==3 && std::string(argv[1])=="--trees") {
        TFile file(argv[2],"RECREATE","",0);
        TNtuple tuple("float","float","x:y");
        TNtupleD tupled("double","double","x:y");
        for(int i=0;i<4;i++) {tuple.Fill(i,-i); tupled.Fill(i,0.25*i);}
        tuple.Write(); tupled.Write();
        TTree tree("leaves","leaves");
        Long_t l=-3; ULong_t u=400; Float16_t half=-3.25; Double32_t low=0.125;
        tree.Branch("signed",&l,"signed/G");
        tree.Branch("unsigned",&u,"unsigned/g");
        tree.Branch("half",&half,"half/f");
        tree.Branch("low",&low,"low/d");
        Float16_t vector[3]={0.5f,-1.f,3.5f}; Double32_t doubles[2]={1.25,-4.5};
        tree.Branch("vector",vector,"vector[3]/f");
        tree.Branch("doubles",doubles,"doubles[2]/d");
        tree.Fill(); tree.Write();
    }
    else if(argc==3 && std::string(argv[1])=="--check-tuples") {
        TFile file(argv[2],"READ");
        auto four = file.Get<TClonesArray>("p4s");
        auto three = file.Get<TClonesArray>("v3s");
        for(auto array : {four,three}) {
            check(array && array->CanBypassStreamer() && array->LowerBound()==-3, "memberwise clones");
            check(array->GetEntries()==4 && array->GetUniqueID()==51, "memberwise clone extent");
        }
        for(int i=0;i<4;i++) {
            auto p = dynamic_cast<TLorentzVector *>(four->At(i-3));
            auto v = dynamic_cast<TVector3 *>(three->At(i-3));
            double x=100.25+i;
            check(p && v && p->GetUniqueID()==1000+i && v->GetUniqueID()==1000+i,"clone IDs");
            check(v->X()==x && v->Y()==-x && v->Z()==x+0.5,"memberwise components");
            check(p->Vect()==*v && p->E()==x+10,"memberwise momentum");
        }
        auto f = file.Get<TNtuple>("selected_float");
        auto d = file.Get<TNtupleD>("selected_double");
        auto empty = file.Get<TNtuple>("empty");
        check(f && d && empty && empty->GetEntries()==0 && empty->GetNvar()==2,"tuple classes");
        check(f->GetEntries()==2 && d->GetEntries()==2 && f->GetNvar()==2 && d->GetNvar()==2,"tuple sizes");
        for(int i=0;i<2;i++) {
            int row=2*i+1;
            check(f->GetEntry(i)>0 && d->GetEntry(i)>0,"tuple row");
            check(f->GetArgs()[0]==row && f->GetArgs()[1]==-row,"float tuple values");
            check(d->GetArgs()[0]==row && d->GetArgs()[1]==0.25*row,"double tuple values");
        }
    }
    else if(argc==2) produce(argv[1]);
    else if(argc==3) snapshot(argv[1],argv[2]);
    else throw std::runtime_error("expected paths");
}
