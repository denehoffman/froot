#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <utility>

void empty_schema() {
    auto model = ROOT::RNTupleModel::Create();
    auto writer =
        ROOT::RNTupleWriter::Recreate(std::move(model), "events", "empty-schema.root");
    writer->Fill();
    writer->Fill();
    writer->CommitDataset();
}
