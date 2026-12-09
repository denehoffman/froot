use super::{ZLIB_BLOCK, ZLIB_WORKSPACE, ZlibEncoder, encode_zlib_block};
use crate::{
    BudgetBuffer, CancellationToken, Error, MemoryBudget, ParallelOptions, cancellation, parallel,
    resources::BudgetArray,
};

// The independent block slot allows expansion. The coordinator falls back to
// the raw record if the assembled representation does not fit.
const BLOCK_OUTPUT: usize = 2 * ZLIB_BLOCK + super::HEADER;

struct BlockWorker {
    encoder: ZlibEncoder,
    output: BudgetBuffer,
    written: Option<usize>,
}

impl ZlibEncoder {
    pub(crate) fn encode_parallel(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        offset: u64,
        token: Option<&CancellationToken>,
        limits: (&MemoryBudget, ParallelOptions),
        require_shrinking_blocks: bool,
    ) -> Result<Option<usize>, Error> {
        let (budget, options) = limits;
        let worker_bytes = size_of::<Option<BlockWorker>>()
            + parallel::HANDLE_BYTES
            + ZLIB_WORKSPACE
            + BLOCK_OUTPUT;
        let count = options
            .workers
            .min(input.len().div_ceil(ZLIB_BLOCK))
            .min(options.available(budget) / worker_bytes);
        if count < 2 {
            return self.encode_unit(input, output, offset, token, require_shrinking_blocks);
        }
        cancellation::check(token, "preparing zlib compression workers", offset)?;
        let mut workers = BudgetArray::empty_slots(budget, count)?;
        for worker in workers.as_mut_slice() {
            *worker = Some(BlockWorker {
                encoder: ZlibEncoder::new(budget, self.level)?,
                output: budget.allocate_at(BLOCK_OUTPUT, "parallel zlib block", offset)?,
                written: None,
            });
        }
        let mut used = 0usize;
        let smaller_than = input.len().min(output.len());
        for wave in input.chunks(ZLIB_BLOCK * count) {
            let active = &mut workers.as_mut_slice()[..wave.len().div_ceil(ZLIB_BLOCK)];
            let jobs = active
                .iter_mut()
                .zip(wave.chunks(ZLIB_BLOCK))
                .map(|(slot, chunk)| {
                    let worker = slot.as_mut().expect("admitted zlib worker");
                    let state = worker.encoder.state.as_mut();
                    let output = worker.output.as_mut_slice();
                    let written = &mut worker.written;
                    move || {
                        cancellation::check(token, "encoding ROOT zlib block", offset)?;
                        *written = encode_zlib_block(state, chunk, output, offset)?;
                        Ok(())
                    }
                });
            parallel::run(budget, jobs, token, offset)?;
            cancellation::check(token, "assembling ROOT zlib blocks", offset)?;
            for (worker, chunk) in active.iter().flatten().zip(wave.chunks(ZLIB_BLOCK)) {
                let Some(written) = worker.written else {
                    return Ok(None);
                };
                if (require_shrinking_blocks && written >= chunk.len())
                    || used.saturating_add(written) >= smaller_than
                {
                    return Ok(None);
                }
                output[used..used + written].copy_from_slice(&worker.output.as_slice()[..written]);
                used += written;
            }
        }
        Ok(Some(used))
    }
}
