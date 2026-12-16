#ifndef FROOT_CONVENTIONAL_RECORDS_H
#define FROOT_CONVENTIONAL_RECORDS_H

#include <TObject.h>

class RunBase : public TObject {
public:
    Int_t run = 0;
    ClassDefOverride(RunBase, 2);
};

class HitPoint : public TObject {
public:
    UInt_t channel = 0;
    Double_t x = 0;
    ClassDefOverride(HitPoint, 3);
};

class RunEvent : public RunBase {
public:
    Int_t ordinal = 0;
    Double_t energy = 0;
    HitPoint point;
    ClassDefOverride(RunEvent, 1);
};

class FloatRecord : public TObject {
public:
    Float_t value = 0;
    ClassDefOverride(FloatRecord, 1);
};

class Measurements : public TObject {
public:
    Bool_t valid = true;
    Char_t sign = -7;
    UChar_t mask = 215;
    Short_t charge = -12000;
    UShort_t count = 52000;
    Int_t index = -123456;
    UInt_t flags = 0x80000001u;
    Long64_t delta = -9007199254740993LL;
    ULong64_t event = 0xf000000000000001ULL;
    Float_t weight = -0.0f;
    Double_t energy = 10.125;
    Short_t single[1] = {-4};
    Int_t bins[2][3] = {{1, 2, 3}, {4, 5, 6}};
    Double_t edges[3] = {-1.5, 0., 2.25};
    Bool_t cuts[3] = {true, false, true};
    HitPoint first;
    HitPoint last;
    ClassDefOverride(Measurements, 1);
};

#endif
