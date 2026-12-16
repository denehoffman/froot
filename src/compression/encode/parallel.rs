use super::{BlockEncoder, MAX_BLOCK, block_size};
use crate::{
    BudgetBuffer, CancellationToken, Error, MemoryBudget, ParallelOptions, cancellation, parallel,
    resources::BudgetArray,
};

// The independent block slot allows expansion. The coordinator falls back to
// the raw record if the assembled representation does not fit.
const BLOCK_OUTPUT: usize = 2 * MAX_BLOCK + super::super::HEADER;

struct BlockWorker {
    encoder: BlockEncoder,
    output: BudgetBuffer,
    written: Option<usize>,
}

impl BlockEncoder {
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
            + self.workspace.bytes() as usize
            + BLOCK_OUTPUT;
        let block = block_size(input.len(), require_shrinking_blocks);
        let count = options
            .workers
            .min(input.len().div_ceil(block))
            .min(options.available(budget) / worker_bytes);
        if count < 2 {
            return self.encode_unit(input, output, offset, token, require_shrinking_blocks);
        }
        cancellation::check(token, "preparing compression workers", offset)?;
        let mut workers = BudgetArray::empty_slots(budget, count)?;
        for worker in workers.as_mut_slice() {
            *worker = Some(BlockWorker {
                encoder: BlockEncoder::new(budget, self.setting)?,
                output: budget.allocate_at(BLOCK_OUTPUT, "parallel compression block", offset)?,
                written: None,
            });
        }
        let mut used = 0usize;
        let smaller_than = input.len().min(output.len());
        for wave in input.chunks(block * count) {
            let active = &mut workers.as_mut_slice()[..wave.len().div_ceil(block)];
            let jobs = active
                .iter_mut()
                .zip(wave.chunks(block))
                .map(|(slot, chunk)| {
                    let worker = slot.as_mut().expect("admitted compression worker");
                    let state = &mut worker.encoder.state;
                    let output = worker.output.as_mut_slice();
                    let written = &mut worker.written;
                    move || {
                        cancellation::check(token, "encoding ROOT compression block", offset)?;
                        *written = state.encode(chunk, output, offset)?;
                        Ok(())
                    }
                });
            parallel::run(budget, jobs, token, offset)?;
            cancellation::check(token, "assembling ROOT compression blocks", offset)?;
            for (worker, chunk) in active.iter().flatten().zip(wave.chunks(block)) {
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
        Ok((used < input.len()).then_some(used))
    }
}
