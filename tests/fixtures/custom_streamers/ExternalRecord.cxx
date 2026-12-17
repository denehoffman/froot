#include "ExternalRecord.h"
#include <TBuffer.h>
#ifdef FROOT_RNTUPLE_STREAMER_INFO
#include <TVirtualStreamerInfo.h>
#endif
#include <stdexcept>

ClassImp(ExternalRecord)

void ExternalRecord::Streamer(TBuffer &buffer) {
    if (buffer.IsReading()) {
        UInt_t start = 0;
        UInt_t count = 0;
        const auto version = buffer.ReadVersion(&start, &count);
        TObject::Streamer(buffer);
        if (version == 1) {
            buffer >> id >> energy;
            momentum.Streamer(buffer);
        } else if (version == 2) {
            momentum.Streamer(buffer);
            buffer >> energy >> id;
        } else {
            throw std::runtime_error("unsupported ExternalRecord version");
        }
        if (buffer.CheckByteCount(start, count, ExternalRecord::IsA()) != 0) {
            throw std::runtime_error("ExternalRecord byte count differs");
        }
    } else {
#ifdef FROOT_RNTUPLE_STREAMER_INFO
        buffer.TagStreamerInfo(ExternalRecord::IsA()->GetStreamerInfo());
#endif
        const auto count = buffer.WriteVersion(ExternalRecord::IsA(), true);
        TObject::Streamer(buffer);
#if FROOT_RECORD_VERSION == 1
        buffer << id << energy;
        momentum.Streamer(buffer);
#else
        momentum.Streamer(buffer);
        buffer << energy << id;
#endif
        buffer.SetByteCount(count, true);
    }
}
