import fc from 'fast-check';

// `pnpm test` and CI keep the run count low. Raise it to search longer.
// A failure prints a seed and a path: FC_SEED and FC_PATH replay it.
const { FC_NUM_RUNS, FC_SEED, FC_PATH } = process.env;
fc.configureGlobal({
  numRuns: Number(FC_NUM_RUNS ?? 10),
  ...(FC_SEED === undefined ? {} : { seed: Number(FC_SEED), path: FC_PATH })
});
