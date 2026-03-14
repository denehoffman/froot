use super::*;
use crate::FormatErrorKind;
use crate::tree::BasketMetadata;

impl TreeCursor<'_> {
    pub(super) fn build_baskets(
        &self,
        frame: Frame,
        write_basket: usize,
        entries: u64,
        basket_bytes: &[u32],
        basket_entry: &[u64],
        basket_seek: &[u64],
    ) -> Result<Vec<BasketMetadata>> {
        if write_basket > basket_bytes.len()
            || write_basket >= basket_entry.len()
            || write_basket > basket_seek.len()
        {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.context_at(frame.start_offset),
            ));
        }

        if entries == 0 {
            return Ok(Vec::new());
        }

        let mut baskets = Vec::with_capacity(write_basket);
        for index in 0..write_basket {
            let compressed_bytes = basket_bytes[index];
            let first_entry = basket_entry[index];
            let next_entry = basket_entry
                .get(index + 1)
                .copied()
                .filter(|entry| *entry != 0 || index + 1 == write_basket)
                .unwrap_or(entries);
            let seek_key = basket_seek[index];

            if compressed_bytes == 0
                || seek_key == 0
                || next_entry <= first_entry
                || next_entry > entries
            {
                return Err(Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    self.context_at(frame.start_offset),
                ));
            }

            baskets.push(BasketMetadata::new(
                seek_key,
                compressed_bytes,
                first_entry,
                next_entry - first_entry,
            ));
        }

        if baskets
            .last()
            .is_none_or(|basket| basket.end_entry() != entries)
        {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.context_at(frame.start_offset),
            ));
        }

        Ok(baskets)
    }

    pub(super) fn read_array_flag(
        &mut self,
        field: &'static str,
        section: &'static str,
    ) -> Result<bool> {
        let flag = self.read_u8(section)?;
        if flag > 1 {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(flag),
                },
                self.context_now(),
            ));
        }
        Ok(flag != 0)
    }

    pub(super) fn read_u32_array_field(
        &mut self,
        field: &'static str,
        len: usize,
        section: &'static str,
    ) -> Result<Vec<u32>> {
        if !self.read_array_flag(field, section)? {
            return Ok(vec![0; len]);
        }

        let mut values = Vec::with_capacity(len);
        for _ in 0..len {
            values.push(self.read_u32(section)?);
        }
        Ok(values)
    }

    pub(super) fn read_u64_array_field(
        &mut self,
        field: &'static str,
        len: usize,
        section: &'static str,
    ) -> Result<Vec<u64>> {
        if !self.read_array_flag(field, section)? {
            return Ok(vec![0; len]);
        }

        let mut values = Vec::with_capacity(len);
        for _ in 0..len {
            values.push(self.read_u64_from_i64(field, section)?);
        }
        Ok(values)
    }
}
