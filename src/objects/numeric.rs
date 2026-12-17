//! Conventional TStreamerBasicType members share one dictionary on read and write.
use super::declaration::Element;
use crate::{FieldType, PrimitiveType};

// ROOT adds kOffsetL to the element code for an inline, fixed-length array.
pub(super) const ARRAY_OFFSET: u32 = 20;

// Legacy dictionaries can retain ROOT typedefs. Keep the recorded name and
// require each caller to check the type code and shape independently.
pub(crate) fn matches_type_name(stored: &[u8], expected: &[u8]) -> bool {
    stored == expected
        || matches!(
            (stored, expected),
            (b"Bool_t", b"bool")
                | (b"Char_t", b"char")
                | (b"UChar_t", b"unsigned char")
                | (b"Short_t", b"short")
                | (b"UShort_t", b"unsigned short")
                | (b"Int_t", b"int")
                | (b"UInt_t", b"unsigned int")
                | (b"long long", b"Long64_t")
                | (b"unsigned long long", b"ULong64_t")
                | (b"Float_t", b"float")
                | (b"Double_t" | b"Stat_t" | b"Axis_t", b"double")
                | (b"Double_t*", b"double*")
        )
}

/// A checked primitive layout. Dimensions are needed only during schema preparation.
#[derive(Clone, Copy)]
pub(crate) struct NumericMember {
    pub kind: PrimitiveType,
    pub bytes: usize,
    axes: [usize; 5],
    rank: usize,
}

impl NumericMember {
    pub(crate) fn from_dictionary(
        name: &[u8],
        code: u32,
        size: u32,
        length: u32,
        rank: u32,
        axes: [u32; 5],
    ) -> Option<Self> {
        let scalar = rank == 0;
        let code = if scalar {
            code
        } else {
            code.checked_sub(ARRAY_OFFSET)?
        };
        let kind = PrimitiveType::ALL.into_iter().find(|&kind| {
            let entry = Element::scalar(b"", b"", kind);
            entry.type_code == code && matches_type_name(name, entry.type_name)
        })?;
        let rank = rank as usize;
        let dimensions = axes.get(..rank)?;
        if dimensions.contains(&0) || axes[rank..].iter().any(|&n| n != 0) {
            return None;
        }
        let count = dimensions
            .iter()
            .copied()
            .try_fold(1u32, u32::checked_mul)?;
        let bytes = count.checked_mul(kind.width() as u32)?;
        let array_len = if scalar { 0 } else { count };
        if length != array_len || size != bytes || bytes > i32::MAX as u32 {
            return None;
        }
        Some(Self {
            kind,
            bytes: bytes as usize,
            axes: axes.map(|n| n as usize),
            rank,
        })
    }

    pub(crate) fn field_type(&self) -> FieldType<'_> {
        if self.rank == 0 {
            FieldType::Primitive(self.kind)
        } else {
            FieldType::FixedArray(self.kind, &self.axes[..self.rank])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_array_declarations_check_rank_extents_and_byte_count() {
        let array = |dims: &[u32]| Element::fixed_array(b"bins", b"", PrimitiveType::F64, dims);
        for dims in [
            &[][..],
            &[0],
            &[1, 0],
            &[1; 6],
            &[u32::MAX],
            &[1 << 14, 1 << 14],
        ] {
            assert!(array(dims).is_none());
        }
        let array = array(&[1, 2, 1, 3, 1]).unwrap();
        assert_eq!(array.size, 48);
        assert_eq!(array.array_len, 6);
        assert_eq!(array.array_dim, 5);
        assert_eq!(array.max_index, [1, 2, 1, 3, 1]);
    }

    #[test]
    fn require_consistent_codes_widths_and_shapes() {
        let layout = NumericMember::from_dictionary;
        assert!(layout(b"Double_t", 8, 8, 0, 0, [0; 5]).is_some());
        assert!(layout(b"Double32_t", 8, 8, 0, 0, [0; 5]).is_none());
        assert!(layout(b"float", 8, 8, 0, 0, [0; 5]).is_none());
        assert!(layout(b"float", 5, 8, 0, 0, [0; 5]).is_none());
        assert!(layout(b"int", 23, 24, 6, 2, [2, 3, 0, 0, 0]).is_some());
        assert!(layout(b"int", 3, 24, 6, 2, [2, 3, 0, 0, 0]).is_none());
        assert!(layout(b"int", 23, 24, 6, 2, [2, 4, 0, 0, 0]).is_none());
        assert!(layout(b"int", 23, 24, 6, 3, [2, 3, 0, 0, 0]).is_none());
        assert!(layout(b"int", 23, 24, 6, 6, [1; 5]).is_none());
        assert!(layout(b"int", 23, 0, 0, 2, [1 << 16, 1 << 16, 0, 0, 0]).is_none());
        assert!(layout(b"long", 4, 8, 0, 0, [0; 5]).is_none());
    }
}
