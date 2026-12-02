// Give the composite action a chance to retry a stalled or slowly trickling download.
// This preload affects only the official downloader process, including ZIP extraction.
// An unreferenced timer lets successful downloads exit immediately.
const { writeSync } = require('node:fs');
const progress = require('./progress.cjs');

const configured = Number(process.env.ELEPHC_ARTIFACT_DOWNLOAD_DEADLINE_SECONDS || '300');
const deadlineSeconds = Number.isFinite(configured) && configured > 0 ? configured : 300;
setTimeout(() => {
  require('./transfer_failure.cjs').deadlineExceeded();
  progress.report();
  writeSync(2, `::error::Artifact download exceeded ${deadlineSeconds} seconds; failing this attempt so the composite action can retry.\n`);
  process.exit(124);
}, deadlineSeconds * 1000).unref();
