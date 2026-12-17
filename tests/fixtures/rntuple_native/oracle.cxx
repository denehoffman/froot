#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleSerialize.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TFile.h>

#include <array>
#include <bit>
#include <cstdint>
#include <iostream>
#include <limits>
#include <stdexcept>
#include <string>
#include <tuple>
#include <type_traits>

constexpr std::uint64_t entries = 53;
using Matrix = std::array<std::array<std::array<float, 3>, 1>, 2>;
using Flags = std::array<bool, 5>;

template <typename T> struct Field {
   using Type = T;
   const char *name;
   unsigned code;
};

constexpr auto fields = std::tuple{
   Field<bool>{"flag", 0}, Field<std::int8_t>{"i8", 3}, Field<std::uint8_t>{"u8", 4},
   Field<std::int16_t>{"i16", 5}, Field<std::uint16_t>{"u16", 6},
   Field<std::int32_t>{"i32", 7}, Field<std::uint32_t>{"u32", 8},
   Field<std::int64_t>{"i64", 9}, Field<std::uint64_t>{"u64", 10},
   Field<float>{"f32", 12}, Field<double>{"f64", 13}, Field<Matrix>{"matrix", 12},
   Field<Flags>{"flags", 0},
};

void require(bool condition)
{
   if (!condition)
      throw std::runtime_error("unexpected RNTuple native fixture");
}

template <typename T> T value(std::uint64_t entry)
{
   const auto i = entry % 6;
   if constexpr (std::is_same_v<T, bool>) {
      return (entry % 7) < 3;
   } else if constexpr (std::is_same_v<T, float>) {
      constexpr std::uint32_t bits[]{0x80000000, 0x7fc01234, 0x7f800000, 0xff800000, 0x00000001, 0x3f800000};
      return std::bit_cast<float>(bits[i]);
   } else if constexpr (std::is_same_v<T, double>) {
      constexpr std::uint64_t bits[]{0x8000000000000000, 0x7ff8000000001234, 0x7ff0000000000000,
                                      0xfff0000000000000, 1, 0x3ff0000000000000};
      return std::bit_cast<double>(bits[i]);
   } else if constexpr (std::is_integral_v<T>) {
      constexpr T cases[]{std::numeric_limits<T>::min(), std::numeric_limits<T>::max(), T(0), T(17),
                           T(std::is_signed_v<T> ? -7 : 19), T(1)};
      return cases[i];
   } else {
      T out{};
      for (std::size_t j = 0; j < out.size(); ++j)
         out[j] = value<typename T::value_type>(entry * out.size() + j);
      return out;
   }
}

template <typename T> bool same(const T &a, const T &b)
{
   if constexpr (std::is_same_v<T, float>)
      return std::bit_cast<std::uint32_t>(a) == std::bit_cast<std::uint32_t>(b);
   else if constexpr (std::is_same_v<T, double>)
      return std::bit_cast<std::uint64_t>(a) == std::bit_cast<std::uint64_t>(b);
   else if constexpr (std::is_arithmetic_v<T>)
      return a == b;
   else {
      for (std::size_t i = 0; i < a.size(); ++i)
         if (!same(a[i], b[i]))
            return false;
      return true;
   }
}

void generate(const char *path)
{
   TFile file((std::string(path) + "?reproducible=native.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto handles = std::apply([&](auto... field) {
      return std::tuple{model->MakeField<typename decltype(field)::Type>(field.name)...};
   }, fields);
   auto c_matrix = model->MakeField<std::int16_t[2][3]>("c_matrix");
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(0);
   options.SetInitialUnzippedPageSize(16);
   options.SetMaxUnzippedPageSize(16);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (std::uint64_t i = 0; i < entries; ++i) {
      std::apply([&](auto &...handle) { ((*handle = value<typename std::decay_t<decltype(handle)>::element_type>(i)), ...); }, handles);
      for (unsigned j = 0; j < 2; ++j)
         for (unsigned k = 0; k < 3; ++k)
            c_matrix.get()[j][k] = std::int16_t(i * 9 + j * 3 + k);
      writer->Fill();
      if (i == 32)
         writer->CommitCluster(true);
   }
}

template <typename T>
void check_field(ROOT::RNTupleReader &reader, Field<T> field)
{
   auto view = reader.GetView<T>(field.name);
   for (auto entry : reader.GetEntryRange())
      require(same(view(entry), value<T>(entry)));
}

void inspect(const char *path, bool producer)
{
   auto reader = ROOT::RNTupleReader::Open("events", path);
   require(reader->GetNEntries() == entries);
   std::apply([&](auto... field) { (check_field(*reader, field), ...); }, fields);
   if (producer) {
      auto view = reader->GetView<std::int16_t[2][3]>("c_matrix");
      for (auto entry : reader->GetEntryRange())
         for (unsigned j = 0; j < 2; ++j)
            for (unsigned k = 0; k < 3; ++k)
               require(view(entry)[j][k] == std::int16_t(entry * 9 + j * 3 + k));
   }
   const auto &desc = reader->GetDescriptor();
   require(desc.GetNPhysicalColumns() == std::tuple_size_v<decltype(fields)> + unsigned(producer));
   unsigned i = 0;
   auto verify_column = [&](auto field) {
      const auto &column = desc.GetColumnDescriptor(i++);
      unsigned char bytes[2];
      ROOT::Internal::RNTupleSerializer::SerializeColumnType(column.GetType(), bytes).Unwrap();
      const auto code = bytes[0] | unsigned(bytes[1]) << 8;
      require(code == field.code);
      const auto &leaf = desc.GetFieldDescriptor(column.GetFieldId());
      std::cout << "column " << field.name << ' ' << column.GetFieldId() << ' ' << leaf.GetTypeName() << ' '
                << code << ' ' << column.GetBitsOnStorage() << '\n';
   };
   std::apply([&](auto... field) { (verify_column(field), ...); }, fields);
   if (producer)
      verify_column(Field<std::int16_t>{"c_matrix", 5});
   for (const auto &cluster : desc.GetClusterIterable()) {
      for (unsigned column = 0; column < desc.GetNPhysicalColumns(); ++column) {
         for (const auto &page : cluster.GetPageRange(column).GetPageInfos()) {
            require(page.HasChecksum());
            std::cout << "page " << cluster.GetId() << ' ' << column << ' ' << page.GetNElements() << ' '
                      << page.GetLocator().GetPosition<std::uint64_t>() << ' ' << page.GetLocator().GetNBytesOnStorage() << '\n';
         }
      }
   }
}

int main(int argc, char **argv)
{
   require(argc == 3);
   if (std::string(argv[1]) == "generate")
      generate(argv[2]);
   else
      inspect(argv[2], std::string(argv[1]) == "producer");
}
